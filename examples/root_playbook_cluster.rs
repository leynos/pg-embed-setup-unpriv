//! Keeps a cluster running for the root-required testing playbook.
//!
//! The playbook in `docs/testing-playbook-root.md` starts this example, copies
//! the printed host, port and superuser name into a `psql` session, and stops
//! the server by pressing Enter. The example selects `CleanupMode::None` so
//! the installation and data directories survive the stop and a later run can
//! reuse the initialized cluster.
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run --release --example root_playbook_cluster
//! ```
//!
//! Root runs delegate PostgreSQL lifecycle commands to `pg_worker`; set
//! `PG_EMBEDDED_WORKER` to the worker binary's absolute path. The example
//! prints the connection details other than the password, and never prints the
//! password itself.

use std::io::{self, Write as _};

use pg_embedded_setup_unpriv::{CleanupMode, TestCluster};

fn main() -> color_eyre::eyre::Result<()> {
    let cluster = TestCluster::new()?.with_cleanup_mode(CleanupMode::None);
    let connection = cluster.connection();

    {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "host={}", connection.host())?;
        writeln!(stdout, "port={}", connection.port())?;
        writeln!(stdout, "user={}", connection.superuser())?;
        writeln!(
            stdout,
            "Press Enter to stop the cluster; the data directory is kept."
        )?;
        stdout.flush()?;
    }

    let mut line = String::new();
    let read = io::stdin().read_line(&mut line)?;
    if read == 0 {
        return Err(color_eyre::eyre::eyre!(
            "stdin closed before Enter was pressed; stopping the cluster"
        ));
    }

    drop(cluster);
    Ok(())
}
