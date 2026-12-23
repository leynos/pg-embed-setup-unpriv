set -eo pipefail
export RUSTFLAGS="-D warnings -Zthreads=8 -Clink-arg=-fuse-ld=mold"
cargo nextest --version
command -v strace || sudo apt-get install -y strace
git restore --source=8ba1d809213e138558d67fb3de0c91f7c81265ae -- .github/workflows/ci.yml
# Archives stay in a private temporary directory. Only the staged
# worker needs to be accessible to privilege-dropped tests through a
# world-traversable directory.
exe_dir="$(mktemp -d /tmp/pg-worker-ci.XXXXXX)"
trap 'rm -rf "$exe_dir"' EXIT
archive_dir="$(mktemp -d)"
trap 'rm -rf "$exe_dir" "$archive_dir"' EXIT
chmod 755 "$exe_dir"
export PG_EMBEDDED_WORKER="$exe_dir/pg_worker"

# Build as the runner user with sccache active, so
# root never compiles and never talks to the runner-owned cache.
# Nextest 0.9.122 expects Cargo’s legacy build-script output path.
export CARGO_UNSTABLE_BUILD_DIR_NEW_LAYOUT=false
cargo build --bin pg_worker --all-features
install -m 755 "$PWD/target/debug/pg_worker" "$PG_EMBEDDED_WORKER"

# Archive both shapes `make test` runs, in the same order. The
# archives record their build options, so root runs omit them.
cargo nextest archive --all-targets --all-features \
  --archive-file "$archive_dir/all-features.tar.zst"
cargo nextest archive --tests --workspace --no-default-features \
  --features dev-worker --archive-file "$archive_dir/dev-worker.tar.zst"

# Root must not use the sccache wrapper setup-rust exports: the server
# it talks to belongs to the runner user, so it cannot write into the
# target directory root created, and a build fails with "Permission
# denied" on its first crate. The empty wrapper is kept as a guard at
# the sudo boundary even though root only runs archived tests.
run_as_root() {
  : "${RUSTUP_HOME:=$HOME/.rustup}"
  : "${CARGO_HOME:=$HOME/.cargo}"
  sudo -E env \
    HOME="$HOME" \
    RUSTUP_HOME="$RUSTUP_HOME" \
    CARGO_HOME="$CARGO_HOME" \
    GITHUB_TOKEN="$GITHUB_TOKEN" \
    PG_EMBEDDED_WORKER="$PG_EMBEDDED_WORKER" \
    PG_EMBED_REQUIRE_LIVE=1 \
    RUSTC_WRAPPER= \
    PATH="$CARGO_HOME/bin:$PATH" \
    "$@"
}
base="$archive_dir/base"
mkdir "$base"
git archive 7330041aec7583cea3d0ff510743ccc8b048ff43 | tar -x -C "$base"
(
  cd "$base"
  cargo test --no-run --all-targets --all-features --message-format json > "$archive_dir/no-run.json"
  cargo nextest list --all-targets --all-features --message-format json > "$archive_dir/base-all-features.json"
  cargo nextest list --tests --workspace --no-default-features --features dev-worker --message-format json > "$archive_dir/base-dev-worker.json"
)
rm -rf "$base/target"
mv target "$archive_dir/hidden"
mkdir -p target/tmp
for shape in all-features dev-worker; do
  run_as_root cargo nextest list --archive-file "$archive_dir/$shape.tar.zst" --workspace-remap "$PWD" --message-format json > "$archive_dir/$shape.json"
  python3 - "$archive_dir" "$shape" <<'PYTHON'
import json, re, sys, pathlib
directory, shape = sys.argv[1:]
if shape == "all-features":
    rows = (json.loads(row) for row in (pathlib.Path(directory)/"no-run.json").read_text().splitlines())
    targets = {row["target"]["name"] for row in rows if row.get("executable")}
    data = json.loads((pathlib.Path(directory)/(shape+".json")).read_text())
    actual = {suite["binary-name"] for suite in data["rust-suites"].values()}
    actual.update(item["name"] for items in data["rust-build-meta"]["non-test-binaries"].values() for item in items)
    print("baseline executable targets",len(targets),"missing",sorted(targets-actual))
    assert targets and targets <= actual
def inventory(prefix):
    suites = json.loads((pathlib.Path(directory)/(prefix+shape+".json")).read_text())["rust-suites"]
    return {(b,re.sub(r"worker_source_respects_precedence::case_\d+_", "worker_source_respects_precedence::", t), v["ignored"]) for b,s in suites.items() for t,v in s["testcases"].items()}
a,b=inventory("base-"),inventory("")
print(shape, len(a), len(b), "missing", sorted(a-b), "added", sorted(b-a), "ignored", sum(t[2] for t in a), sum(t[2] for t in b))
assert not a-b and not any(t[2] for t in b-a)
PYTHON
done
seq=0
run_as_root strace -f -e trace=execve -s 256 -o "$archive_dir/trace-$((++seq))" cargo nextest run \
  --archive-file "$archive_dir/all-features.tar.zst" \
  --workspace-remap "$PWD"
run_as_root strace -f -e trace=execve -s 256 -o "$archive_dir/trace-$((++seq))" cargo nextest run \
  --archive-file "$archive_dir/dev-worker.tar.zst" \
  --workspace-remap "$PWD"


sudo awk -F '"' '/execve\(/ && / = 0$/ {print $2}' "$archive_dir"/trace-* | sort | uniq -c > "$archive_dir/paths"
grep -E '/(pg_worker|pg_worker_hang|pgtestkit|root_playbook_cluster_bin)$' "$archive_dir/paths"
if grep -E '/(rustc|rustdoc|clang|gcc|cc)$' "$archive_dir/paths"; then exit 1; fi
echo 'Both isolated root suites passed without compiler execution'
sudo chown -R "$(id -u):$(id -g)" target
mv target "$archive_dir/scratch"
mv "$archive_dir/hidden" target
