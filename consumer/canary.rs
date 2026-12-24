//! The fresh-consumer canary: a downstream program that names the public entry
//! point. The check builds it and does not run it, because starting a cluster
//! downloads `PostgreSQL`.

fn main() {
    let start: fn() -> pgtestkit::BootstrapResult<pgtestkit::TestCluster> =
        pgtestkit::TestCluster::new;
    let _ = start;
}
