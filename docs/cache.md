# Shared binary cache

The `pgtestkit` crate provides a shared binary cache that stores PostgreSQL
binaries across test runs. When `TestCluster` creates a cluster, it first
checks the cache for a matching version. If binaries are found, they are copied
to the installation directory, avoiding the download cost. After a successful
download, the cache is populated so subsequent runs benefit.

## Cache location

The cache directory is resolved using the following priority:

1. `PG_BINARY_CACHE_DIR` environment variable (when set and non-empty)
2. `$XDG_CACHE_HOME/pg-embedded/binaries` (XDG Base Directory Specification
   cache location, when `XDG_CACHE_HOME` is set)
3. `~/.cache/pg-embedded/binaries` (home directory fallback)
4. `{temp_dir}/pg-embedded/binaries` (platform temporary directory as last
   resort)

The implementation uses the platform's portable temporary directory
(`std::env::temp_dir()`) rather than hardcoding `/tmp`, ensuring the cache
functions correctly across different operating systems and in restricted
environments such as Continuous Integration (CI) containers where the home
directory may be inaccessible.

## Warming the cache in CI

Run the `pgtestkit` binary before the test step with the same
`PG_BINARY_CACHE_DIR` and `PG_VERSION_REQ`. It fills this cache, and the test
processes then copy from it instead of downloading. Population is best effort:
it is skipped when the cache lock cannot be taken, and the tests then download
as before. So the tests are free of network access only once the warm step has
left a complete entry (a version directory with its `.complete` marker and
`bin/`), which CI should check. The users' guide section "Transient bootstrap
failures in CI" gives the full pattern.

## Cache structure

```plaintext
{cache_dir}/
  .locks/
    17.4.0.lock
    16.3.0.lock
  17.4.0/
    .complete
    bin/
      postgres
      pg_ctl
      ...
    lib/
      ...
    share/
      ...
  16.3.0/
    .complete
    bin/
    lib/
    share/
```

- **`.locks/`**: Contains per-version lock files for cross-process coordination.
- **`{version}/`**: Version-specific directories holding extracted binaries.
- **`.complete`**: Marker file indicating a valid, complete cache entry.

A cache entry is valid when the `.complete` marker and the `bin/` subdirectory
exist and, if it carries `share/timezone`, both `UTC` and `Etc/UTC` resolve
there. Other entries are ignored during cache lookups. `populate_cache` removes
an entry's marker before it writes, and refuses a source that fails the same
check.

## Version matching

The cache supports semver version requirements. When `TestCluster` requests
`^17`, the cache scans for directories whose names parse as valid semver
versions matching the requirement. The highest matching version is selected.

For example, with cached versions `17.2.0` and `17.4.0`, a requirement of `^17`
matches `17.4.0`.

## Cross-process coordination

The cache uses file-based advisory locking with `fs4` on every platform:
`flock(2)` on Unix and whole-file `LockFileEx` on Windows[^1]. It coordinates
concurrent access:

- **Shared locks**: Acquired when reading from the cache. Multiple readers can
  access the same version concurrently.
- **Exclusive locks**: Acquired when downloading or populating the cache,
  preventing concurrent writes.

Locks are per-version, allowing different versions to be downloaded in parallel
without contention.

The locks are advisory: every process that uses `CacheLock` honours them, but a
process that ignores them can still touch the cache. Acquisition blocks until
the lock is available, with no timeout, so a caller must never hold a
conflicting guard for the same key on one thread. Upgrading a shared guard to
exclusive is unsupported; drop the shared guard first.

Extension installation runs after the archive lock is released, and
`install_archive` re-verifies the archive digest at that point, so the bytes it
writes are the bytes the manifest recorded.

## Integration with TestCluster

`TestCluster` integrates with the cache transparently:

1. Before setup, the cluster checks the cache for a matching version.
2. On cache hit, binaries are copied to the installation directory and
   `trust_installation_dir` is set to skip re-validation.
3. On cache miss, binaries are downloaded normally.
4. After a successful download, the cluster populates the cache for future use.

Cache operations are best-effort: failures log warnings and fall back to normal
downloads without blocking test execution.

## Environment variables

Table: Environment variables used by the binary cache.

| Variable              | Description                           |
| --------------------- | ------------------------------------- |
| `PG_BINARY_CACHE_DIR` | Override the cache directory location |
| `XDG_CACHE_HOME`      | Standard XDG cache base directory     |

## Startup sequence

Figure: `TestCluster` startup with binary cache integration.

```mermaid
sequenceDiagram
    actor TestAuthor
    participant TestCode
    participant TestCluster
    participant startup as startup module
    participant cache_integration as cache_integration module
    participant cache as cache module
    participant CacheLock
    participant installation as installation module
    participant PostgreSQL

    TestAuthor->>TestCode: run_tests()
    TestCode->>TestCluster: new()
    activate TestCluster

    TestCluster->>TestCluster: bootstrap_for_tests()
    Note right of TestCluster: Resolves settings from<br/>environment and config

    TestCluster->>startup: cache_config_from_bootstrap(bootstrap)
    startup-->>TestCluster: cache_config

    TestCluster->>startup: start_postgres(runtime, bootstrap, env_vars, cache_config)
    activate startup

    startup->>cache_integration: try_use_binary_cache(config, version_req, bootstrap)
    activate cache_integration

    cache_integration->>cache: find_matching_cached_version(cache_dir, version_req)

    alt cache_hit
        cache-->>cache_integration: (version, source_dir)
        cache_integration->>CacheLock: acquire_shared(cache_dir, version)
        CacheLock-->>cache_integration: lock

        Note right of cache_integration: Double-check after<br/>acquiring lock
        cache_integration->>cache: check_cache(cache_dir, version)
        cache-->>cache_integration: CacheLookupResult::Hit { source_dir }

        cache_integration->>cache: copy_from_cache(source_dir, target_dir)
        cache-->>cache_integration: Ok(())

        Note right of cache_integration: Update bootstrap settings
        cache_integration->>cache_integration: set installation_dir
        cache_integration->>cache_integration: set trust_installation_dir = true
        cache_integration->>cache_integration: set exact version requirement

        cache_integration-->>startup: true
    else cache_miss
        cache-->>cache_integration: None
        cache_integration-->>startup: false
    end
    deactivate cache_integration

    startup->>startup: handle_privilege_lifecycle(privileges, runtime, bootstrap, env_vars)

    alt root_privileges
        startup->>startup: invoke_lifecycle_root(runtime, bootstrap, env_vars)
        Note right of startup: Worker subprocess<br/>manages PostgreSQL
    else unprivileged
        startup->>PostgreSQL: new(settings)
        startup->>startup: invoke_lifecycle(runtime, bootstrap, env_vars, embedded)
        PostgreSQL->>PostgreSQL: setup()
        PostgreSQL->>PostgreSQL: start()
    end

    opt cache_miss
        startup->>cache_integration: try_populate_binary_cache(config, settings)
        activate cache_integration

        cache_integration->>installation: resolve_installed_dir(settings)
        installation-->>cache_integration: installed_dir

        cache_integration->>cache_integration: extract_version_from_path(installed_dir)

        Note right of cache_integration: Skip if already cached
        cache_integration->>cache: check_cache(cache_dir, version)
        cache-->>cache_integration: CacheLookupResult::Miss

        cache_integration->>CacheLock: acquire_exclusive(cache_dir, version)
        CacheLock-->>cache_integration: lock

        Note right of cache_integration: Double-check after<br/>acquiring exclusive lock
        cache_integration->>cache: check_cache(cache_dir, version)
        cache-->>cache_integration: CacheLookupResult::Miss

        cache_integration->>cache: populate_cache(source, cache_dir, version)
        cache-->>cache_integration: Ok(())

        deactivate cache_integration
    end

    startup-->>TestCluster: StartupOutcome
    deactivate startup

    TestCluster-->>TestCode: TestCluster instance
    deactivate TestCluster
```

## Cache entries and stale time-zone data

`pg-embed-setup-unpriv` releases 0.4.0 to 0.6.3 could write a stale entry. Their
`postgresql_archive` dependency dropped tar hard links, which is how many
`PostgreSQL` archives on Linux and macOS store most zone names (18.6.1 and
later, and recent builds of older majors). Such an entry has its `.complete`
marker and `bin/` directory but no `share/timezone/UTC`, so a session that
names UTC fails with `invalid value for parameter "TimeZone"`. Releases from
0.7.0 extract the links, so entries they filled from an empty cache are whole.

The library does not serve a stale entry:

- A lookup skips it, so a version range takes the next good entry.
- When none is left, the archive is fetched and the entry is repaired under its
  exclusive lock. A warning names the rejected path and the missing file.
- If that fetch fails, for instance offline, the error names them too. Restore
  network access, or delete the entry and let a connected run refill it.

A tree that cannot be read, for instance for want of permission, is not called
stale. Such a cache entry is left alone with a warning, and such an
installation fails the bootstrap with the underlying error.

A stale installation directory is different, because a server may be running
from it. A good cache entry copied over it adds the missing files. Without one,
the bootstrap fails with an error naming the directory. The library neither
repairs nor removes it. Before deleting it, stop any server running from it and
move out any data directory inside it. Its `.pgpass` file may hold the only
stored password, so keep that password if a cluster still needs it. Then delete
the directory and retry.

An archive that the current run extracted itself is used even if it fails the
check, with a warning, so that it is not fetched again on every run. The tree
records this in a `.pgtestkit-extracted` file.

## Cache maintenance

The cache does not perform automatic cleanup. Stop every process that uses the
cache before clearing entries: the full-cache command below also removes
`.locks/`, while the per-version command removes only that version's directory
and leaves `.locks/` in place.

To clear stale entries:

```bash
rm -rf ~/.cache/pg-embedded/binaries
```

Or remove specific versions:

```bash
rm -rf ~/.cache/pg-embedded/binaries/16.3.0
```

Deleting a lock file that another process still holds breaks the next caller on
Windows: the name stays unusable until that handle closes, and the next caller
fails to open it with `ERROR_ACCESS_DENIED` (os error 5). That is how the early
non-Unix implementation failed: it removed its temporary lock file while still
holding the handle. On Unix the name is simply detached, so the same mistake
fails silently instead.

[^1]: `fs4` 1.1.0: <https://crates.io/crates/fs4>.
