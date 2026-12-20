"""Independent root-step fixture and guarded mutation helper."""

_ROOT_SCRIPT = r"""exe_dir="$(mktemp -d /tmp/pg-worker-ci.XXXXXX)"
archive_dir="$(mktemp -d)"
trap 'rm -rf "$exe_dir" "$archive_dir"' EXIT
chmod 755 "$exe_dir"
export PG_EMBEDDED_WORKER="$exe_dir/pg_worker"
export PGTESTKIT_TEST_ROOT_PLAYBOOK_BIN="$exe_dir/root_playbook_cluster"

export CARGO_UNSTABLE_BUILD_DIR_NEW_LAYOUT=false
cargo build --bin pg_worker --all-features
cargo build --example root_playbook_cluster
install -m 755 "$PWD/target/debug/pg_worker" "$PG_EMBEDDED_WORKER"
install -m 755 "$PWD/target/debug/examples/root_playbook_cluster" \
  "$PGTESTKIT_TEST_ROOT_PLAYBOOK_BIN"

cargo nextest archive --all-targets --all-features \
  --archive-file "$archive_dir/all-features.tar.zst"
cargo nextest archive --tests --workspace --no-default-features \
  --features dev-worker --archive-file "$archive_dir/dev-worker.tar.zst"

run_as_root() {
  : "${RUSTUP_HOME:=$HOME/.rustup}"
  : "${CARGO_HOME:=$HOME/.cargo}"
  sudo -E env \
    HOME="$HOME" \
    RUSTUP_HOME="$RUSTUP_HOME" \
    CARGO_HOME="$CARGO_HOME" \
    GITHUB_TOKEN="$GITHUB_TOKEN" \
    PG_EMBEDDED_WORKER="$PG_EMBEDDED_WORKER" \
    PGTESTKIT_TEST_ROOT_PLAYBOOK_BIN="$PGTESTKIT_TEST_ROOT_PLAYBOOK_BIN" \
    PG_EMBED_REQUIRE_LIVE=1 \
    RUSTC_WRAPPER= \
    PATH="$CARGO_HOME/bin:$PATH" \
    "$@"
}
run_as_root cargo nextest run \
  --archive-file "$archive_dir/all-features.tar.zst" \
  --workspace-remap "$PWD"
run_as_root cargo nextest run \
  --archive-file "$archive_dir/dev-worker.tar.zst" \
  --workspace-remap "$PWD"

RUSTFLAGS= PG_EMBED_REQUIRE_LIVE=1 make test-doc
"""


def _changed(old: str, new: str, *, source: str = _ROOT_SCRIPT) -> str:
    """Replace one reference-script fragment and require it to exist."""
    assert old in source, f"the mutation target {old!r} must exist"
    return source.replace(old, new, 1)
