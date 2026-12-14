# Root-required testing playbook

This document provides copy-pastable recipes for working with PostgreSQL
clusters in root-required workflows. These recipes assume execution with
elevated privileges on Linux, where the helper prepares directories for the
`sandbox` user and delegates lifecycle commands to the `pg_worker` subprocess.

## Prerequisites

- Root or elevated privileges on Linux
- `pg_embedded_setup_unpriv` binary built and available
- `pg_worker` binary built, with `PG_EMBEDDED_WORKER` set to its absolute path
  in the elevated shell
- PostgreSQL version configured via environment variables or defaults
- Network access to download PostgreSQL binaries if not cached

Build both binaries and point the helper at the worker before running a recipe:

<!-- tested-example: root-playbook-prerequisites -->
```bash
cargo build --release --bins
export PG_EMBEDDED_WORKER="$PWD/target/release/pg_worker"
```

Root executions delegate PostgreSQL lifecycle commands to that worker. Set the
absolute path in every elevated shell that runs the recipes.

## Starting a cluster

### Full bootstrap with a live cluster

The `root_playbook_cluster` example prepares the installation and data
directories, applies correct ownership for the sandbox user, initializes the
PostgreSQL cluster with the supplied credentials, and starts the server. Root
executions automatically delegate setup to the worker subprocess. The example
keeps the server running until you press Enter, then stops it and leaves both
directories in place.

The example prints the host, port, and superuser name, but never the password.

Read a strong, unique password from a password manager or generator without
echoing it. Run this step on its own, so the hidden prompt reads only the typed
password:

<!-- tested-example: root-playbook-full-bootstrap-password -->
```bash
# Keep the password out of shell traces and the terminal.
set +x

# Type the password at the hidden prompt. -r preserves backslashes, and
# IFS= (the internal field separator) preserves leading and trailing whitespace.
IFS= read -rs PG_PASSWORD
```

Then export the configuration and start the example:

<!-- tested-example: root-playbook-full-bootstrap -->
```bash
printf '\n'

export PG_VERSION_REQ="=16.4.0"
export PG_RUNTIME_DIR="/var/tmp/pg-embedded-testing/install"
export PG_DATA_DIR="/var/tmp/pg-embedded-testing/data"
export PG_SUPERUSER="postgres"

if [ -z "${PG_PASSWORD:+set}" ]; then
  printf '%s\n' 'PG_PASSWORD is unset or empty; supply a strong, unique password.' >&2
  false
else
  export PG_PASSWORD
  cargo run --release --example root_playbook_cluster
fi
```

The guard reports an unset or empty `PG_PASSWORD` on standard error and skips
the example without printing the value. The `false` makes the pasted block fail
without closing an interactive shell.

For an existing cluster, enter the password that initialized it. The helper
reuses the existing data directory, and `PG_PASSWORD` does not change the
cluster's password. If you do not have that password, keep the configuration
exports from the fence, skip the password lines, run `unset PG_PASSWORD`, and
invoke the example directly rather than through the guarded fence (whose
`PG_PASSWORD` check would reject the unset value):

<!-- tested-example: root-playbook-existing-cluster-direct -->
```sh
cargo run --release --example root_playbook_cluster
```

The bootstrap then reads the password stored in `$PG_RUNTIME_DIR/.pgpass`. A
`password` supplied by a configuration file also counts as explicit, so remove
it before relying on the stored value. An exported `PG_PASSWORD` overrides the
stored password and can cause authentication failures.

### Using the RAII helper from code

For test suites, the `TestCluster` RAII wrapper provides automatic lifecycle
management. The helper detects execution context and routes root operations
through the worker subprocess.

<!-- tested-example: root-playbook-raii-helper -->
```rust
use pg_embedded_setup_unpriv::TestCluster;

// Start the cluster; the guard stops it when dropped.
let cluster = TestCluster::new().expect("failed to start cluster");

let conn_str = cluster.connection().database_url("postgres");

// Use cluster...

// Drop stops the server and applies the cleanup mode.
```

### Incremental setup and start

Separate setup and start steps allow customization between initialization and
launching the server process. The `pg_embedded_setup_unpriv` CLI is the
setup-only entry point: it initializes the cluster and leaves the server
stopped.

Read a strong, unique password as in the full bootstrap, running this step on
its own:

<!-- tested-example: root-playbook-incremental-password -->
```bash
set +x
IFS= read -rs PG_PASSWORD
```

Then export the configuration and run the setup-only command:

<!-- tested-example: root-playbook-incremental-setup -->
```bash
printf '\n'

export PG_VERSION_REQ="=16.4.0"
export PG_RUNTIME_DIR="/var/tmp/pg-embedded-testing/install"
export PG_DATA_DIR="/var/tmp/pg-embedded-testing/data"
export PG_SUPERUSER="postgres"

if [ -z "${PG_PASSWORD:+set}" ]; then
  printf '%s\n' 'PG_PASSWORD is unset or empty; supply a strong, unique password.' >&2
  false
else
  export PG_PASSWORD
  cargo run --release --bin pg_embedded_setup_unpriv
fi
```

Apply custom configuration to the data directory if needed, then start the
server with the example:

<!-- tested-example: root-playbook-incremental-start -->
```bash
# Append custom settings to the data directory's postgresql.conf.
tee -a "$PG_DATA_DIR/postgresql.conf" < custom_postgresql.conf

cargo run --release --example root_playbook_cluster
```

Existing-cluster reuse follows the full bootstrap guidance: enter the original
password, or keep the configuration exports, skip the password lines, and run
`unset PG_PASSWORD` before invoking the setup command and the example directly
(not through the guarded fence, whose `PG_PASSWORD` check would reject the
unset value):

<!-- tested-example: root-playbook-incremental-direct -->
```sh
cargo run --release --bin pg_embedded_setup_unpriv
```

Both then reuse the password stored in `$PG_RUNTIME_DIR/.pgpass`.

## Seeding data

### Using `psql` directly

Connect to the running cluster from a second terminal and execute SQL scripts
or commands. Keep the example running in the first terminal: stopping it stops
the server.

Use the host, port, and superuser name that the example printed. Enter the
cluster's actual password at the hidden prompt by running this step on its own;
the recipe never places a known password in your shell history:

<!-- tested-example: root-playbook-psql-password -->
```bash
# Keep the password out of shell traces and the terminal.
set +x

# Type the cluster password at the hidden prompt.
IFS= read -rs PGPASSWORD
```

Then replace the placeholders and run the queries:

<!-- tested-example: root-playbook-psql -->
```bash
printf '\n'

# In a second terminal, replace each placeholder with the value the example
# printed. The cluster chooses an ephemeral port unless PG_PORT is set, so a
# placeholder that is left unchanged makes psql fail rather than connect to a
# stale default.
export PGHOST="<host printed by the example>"
export PGPORT="<port printed by the example>"
export PGUSER="<user printed by the example>"

# This second terminal does not inherit the first's exports. Set the same
# PG_RUNTIME_DIR used to start the cluster (the default is shown) so the
# psql lookup below reads the matching install tree.
: "${PG_RUNTIME_DIR:=/var/tmp/pg-embedded-testing/install}"

# Prefer a psql already on PATH; otherwise add the embedded client's bin
# directory, which versioned installs nest under <version>/bin.
if ! command -v psql >/dev/null 2>&1; then
  PSQL_BIN="$(find "$PG_RUNTIME_DIR" \
    -path '*/bin/psql' -type f 2>/dev/null | sort -V | tail -n 1)"
  if [ -n "$PSQL_BIN" ]; then
    PATH="$(dirname "$PSQL_BIN"):$PATH"
    export PATH
  fi
fi

if [ -z "${PGPASSWORD:+set}" ]; then
  printf '%s\n' 'PGPASSWORD is unset or empty; supply the cluster password.' >&2
  false
elif ! command -v psql >/dev/null 2>&1; then
  printf '%s\n' 'no psql on PATH and none found under PG_RUNTIME_DIR' >&2
  false
else
  export PGPASSWORD

  # Run a schema migration script.
  psql -X -d postgres -f schema/migrations/001_initial.sql

  # Execute ad-hoc SQL.
  psql -X -d postgres -c "CREATE TABLE users (id SERIAL PRIMARY KEY, name TEXT NOT NULL);"
fi
```

Always name the `postgres` database with `-d postgres`. Do not point
`PGPASSFILE` at `$PG_RUNTIME_DIR/.pgpass`: that file records the password
`initdb` used, but it is not a libpq password file. The `psql` password is the
cluster password entered above. The password stays exported for the fixture
recipe below; run `unset PGPASSWORD` when you have finished the session.

### Using Diesel ORM

For Rust applications using Diesel, establish a connection to the embedded
cluster and run migrations programmatically.

<!-- tested-example: root-playbook-diesel -->
```rust
use diesel::prelude::*;
use diesel_migrations::{MigrationHarness, Migrations};

let database_url = cluster.connection().database_url("postgres");
let mut conn = PgConnection::establish(&database_url)?;

// Run embedded migrations
conn.run_pending_migrations(Migrations::find_migrations_directory()?)
    .expect("failed to run migrations");

// Insert test data
diesel::insert_into(users::table)
    .values(name.eq("Test User"))
    .execute(&mut conn)?;
```

### Using `sqlx`

For projects using `sqlx`, the embedded cluster works identically to any
PostgreSQL instance.

<!-- tested-example: root-playbook-sqlx -->
```rust
use sqlx::PgPool;

let pool = PgPool::connect(&cluster.connection().database_url("postgres")).await?;

// Create schema
sqlx::query(include_str!("schema.sql"))
    .execute(&pool)
    .await?;

// Seed data
sqlx::query("INSERT INTO products (name, price) VALUES ($1, $2)")
    .bind("Widget")
    .bind(9.99)
    .execute(&pool)
    .await?;
```

### Loading fixture data from file

For repeatable test fixtures, prepare SQL files and load them after cluster
initialization.

<!-- tested-example: root-playbook-fixtures -->
```bash
# Create fixture directory structure
mkdir -p fixtures/data

# Prepare fixture file: fixtures/data/001_test_data.sql
# -- fixtures/data/001_test_data.sql --
# BEGIN;
# INSERT INTO users (name, email) VALUES
#     ('Alice', 'alice@example.com'),
#     ('Bob', 'bob@example.com');
# COMMIT;

# Load fixtures in order using the connection parameters exported above
for file in fixtures/data/*.sql; do
    psql -d postgres -f "$file"
done

# Remove the password from this shell's environment when finished
unset PGPASSWORD
```

## Cleaning up

### Stopping the live cluster

Press Enter in the terminal that runs `root_playbook_cluster`. The example
drops its cluster guard, which shuts down the PostgreSQL server cleanly,
waiting for connections to close and checkpointing data. Because the example
selects `CleanupMode::None`, the installation and data directories remain
intact for subsequent restarts.

If an example process was killed, stop the server it left behind as the sandbox
user, then reuse or remove the directories:

<!-- tested-example: root-playbook-stop -->
```bash
# Defaults match the recipes above; values already set are kept.
: "${PG_RUNTIME_DIR:=/var/tmp/pg-embedded-testing/install}"
: "${PG_DATA_DIR:=/var/tmp/pg-embedded-testing/data}"

# Select the installed pg_ctl; versioned installs nest it under <version>/bin.
if [ -x "$PG_RUNTIME_DIR/bin/pg_ctl" ]; then
  PG_CTL="$PG_RUNTIME_DIR/bin/pg_ctl"
else
  PG_CTL="$(find "$PG_RUNTIME_DIR" -path '*/bin/pg_ctl' -type f 2>/dev/null | sort -V | tail -n 1)"
fi

if [ ! -x "$PG_CTL" ]; then
  printf '%s\n' "no pg_ctl found under $PG_RUNTIME_DIR" >&2
  false
else
  sudo -u nobody "$PG_CTL" -D "$PG_DATA_DIR" stop -m fast
fi
```

### Manual cleanup of data directories

Remove all prepared directories when a fresh environment is required.

<!-- tested-example: root-playbook-manual-cleanup -->
```bash
export PG_RUNTIME_DIR="/var/tmp/pg-embedded-testing/install"
export PG_DATA_DIR="/var/tmp/pg-embedded-testing/data"

# Remove directories (requires root for ownership adjustments)
rm -rf "$PG_RUNTIME_DIR" "$PG_DATA_DIR"
```

Warning: this operation is destructive and cannot be undone. Ensure no active
processes are using the directories before removal.

### Using RAII automatic cleanup

The `TestCluster` wrapper stops the cluster when dropped and applies its
cleanup mode. The default `CleanupMode::DataOnly` removes the data directory
and keeps the installation directory; `CleanupMode::Full` removes both; the
playbook example selects `CleanupMode::None` to keep both.

<!-- tested-example: root-playbook-raii-cleanup -->
```rust
use pg_embedded_setup_unpriv::{CleanupMode, TestCluster};

{
    // The default mode stops the server and removes the data directory.
    let cluster = TestCluster::new().expect("failed to start cluster");

    // Use cluster...

} // Drop stops the server and applies the cleanup mode.

// Remove the installation directory if it is no longer needed.
std::fs::remove_dir_all("/var/tmp/pg-embedded-testing/install")?;
```

To keep both directories, build the cluster with
`TestCluster::new()?.with_cleanup_mode(CleanupMode::None)`.

## Idempotent operations

### Re-running setup

The setup-only CLI and the full bootstrap are idempotent and may be executed
multiple times safely. The first run creates the directories and initializes
the cluster; later runs verify the setup, reuse the existing cluster, and skip
redundant work.

<!-- tested-example: root-playbook-rerun-setup -->
```bash
# First setup - creates directories and initializes the cluster.
cargo run --release --bin pg_embedded_setup_unpriv

# Subsequent setups - verify the prepared directories and skip finished work.
cargo run --release --bin pg_embedded_setup_unpriv
```

Root executions re-apply ownership and permissions on every invocation to
guarantee the sandbox user can access the prepared directories.

### Starting and stopping

Starting is not idempotent: each example process owns the postmaster for its
lifetime. Stop the running example with Enter before starting another against
the same data directory; a second server cannot bind the same port and data
directory. Once the example has stopped, re-running it starts the server
against the preserved data directory without reinitializing the cluster.

The example reports a failed start and exits non-zero when the server cannot
start, including when another process already holds the port.

## Troubleshooting

### Permission denied errors

If permission errors occur, verify the sandbox user has correct ownership of
the prepared directories.

<!-- tested-example: root-playbook-permissions -->
```bash
export PG_RUNTIME_DIR="/var/tmp/pg-embedded-testing/install"
export PG_DATA_DIR="/var/tmp/pg-embedded-testing/data"

# Check ownership
ls -ld "$PG_RUNTIME_DIR" "$PG_DATA_DIR"

# Re-apply ownership if needed
chown -R "nobody:$(id -gn nobody)" "$PG_RUNTIME_DIR" "$PG_DATA_DIR"

# Re-run setup to verify
cargo run --release --bin pg_embedded_setup_unpriv
```

### Port already in use

If the configured port is already in use, either stop the conflicting process
or configure a different port. Use the port the example printed, or the value of
`PG_PORT` when it is set; do not assume 5432.

<!-- tested-example: root-playbook-port -->
```bash
# Set PG_PORT to the port the example printed, or keep the value already set.
: "${PG_PORT:?Set PG_PORT to the port printed by the example}"
sudo lsof -nP -iTCP:"$PG_PORT" -sTCP:LISTEN

# Option 1: stop that listener; replace the placeholder with its PID
sudo kill "<PID from the lsof output>"

# Option 2: use a different port and start the example
export PG_PORT="5433"
cargo run --release --example root_playbook_cluster
```

### Worker subprocess not found

If the helper cannot locate the `pg_worker` binary, ensure the build completed
successfully and point the elevated shell at the worker's absolute path.

<!-- tested-example: root-playbook-worker -->
```bash
# Verify the worker binary exists
cargo build --release --bin pg_worker
ls -lh target/release/pg_worker

# Point the helper at the absolute path
export PG_EMBEDDED_WORKER="$PWD/target/release/pg_worker"
```

### Data directory corruption

If the data directory becomes corrupted, remove it and re-run setup.

<!-- tested-example: root-playbook-corruption -->
```bash
export PG_DATA_DIR="/var/tmp/pg-embedded-testing/data"

# Backup corrupted data if needed for investigation
mv "$PG_DATA_DIR" "$PG_DATA_DIR.corrupted"

# Re-running setup creates a fresh data directory
cargo run --release --bin pg_embedded_setup_unpriv
```
