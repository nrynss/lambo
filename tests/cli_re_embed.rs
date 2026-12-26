//! #396: a command that `lambo re-embed` names in its report, run by a shell
//! as it is printed, reaches the store that the run itself had.
#![cfg(all(feature = "store-sqlite", feature = "embed-fixture", unix))]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

mod common;
use common::ScratchDir;

const SESSION: &str = "a session";
const AGENT: &str = "it's me";

/// The output of a command that succeeded, both streams.
fn succeeded(output: Output) -> String {
    let said = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{said}");
    said
}

/// A SQLite store under `dir`, its `lambo.toml`, and [`SESSION`] in it with
/// two concepts.
fn store_with_the_session(dir: &Path) -> (PathBuf, PathBuf) {
    std::fs::create_dir_all(dir).unwrap();
    let (database, config) = (dir.join("memory.sqlite"), dir.join("lambo.toml"));
    let toml = format!(
        "[store]\nkind = \"sqlite\"\npath = \"{}\"\n[embedder]\nkind = \"fixture\"\ndim = 1024\n",
        database.display()
    );
    std::fs::write(&config, toml).unwrap();
    let lambo = |args: &[&str]| {
        let mut command = common::lambo_command();
        command.arg("--config").arg(&config).args(args);
        succeeded(command.output().expect("run lambo"));
    };
    lambo(&["provision"]);
    let writer = ["--session", SESSION, "--agent", AGENT, "--kind", "entity"];
    for content in ["user schema", "auth middleware"] {
        lambo(&[&["derive", "--content", content][..], &writer[..]].concat());
    }
    (database, config)
}

async fn pool(database: &Path) -> sqlx::SqlitePool {
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(database);
    sqlx::SqlitePool::connect_with(options).await.unwrap()
}

async fn sql(database: &Path, statement: &'static str) {
    let pool = pool(database).await;
    sqlx::query(statement).execute(&pool).await.unwrap();
    pool.close().await;
}

/// How many concepts in `database` have no vector.
async fn without_vector(database: &Path) -> i64 {
    let pool = pool(database).await;
    let statement = "SELECT COUNT(*) FROM concepts WHERE embedding IS NULL";
    let count = sqlx::query_scalar(statement)
        .fetch_one(&pool)
        .await
        .unwrap();
    pool.close().await;
    count
}

/// Two stores hold a session of the same name. The run's store is named with
/// `--config`, by a path with a space and a quote in it; the other one is
/// what `./lambo.toml` selects. The run cannot write the pin, so it names
/// the command that repairs it. A shell runs that command from the same
/// directory with the same environment: the run's store is rewritten and its
/// pin written, and the other store is left alone.
#[tokio::test]
async fn a_command_named_by_re_embed_reaches_the_store_of_the_run() {
    let scratch = ScratchDir::new("lambo-re-embed-named");
    let (database, config) = store_with_the_session(&scratch.join("the run's store"));
    let here = scratch.join("here");
    let (other, _) = store_with_the_session(&here);

    // The store refuses every write of a pin.
    for statement in [
        "CREATE TRIGGER no_pin_insert BEFORE INSERT ON store_meta \
         WHEN NEW.key LIKE 'embedder_fingerprint:%' \
         BEGIN SELECT RAISE(ABORT, 'no pin today'); END",
        "CREATE TRIGGER no_pin_update BEFORE UPDATE ON store_meta \
         WHEN NEW.key LIKE 'embedder_fingerprint:%' \
         BEGIN SELECT RAISE(ABORT, 'no pin today'); END",
    ] {
        sql(&database, statement).await;
    }
    let mut run = common::lambo_command();
    run.current_dir(&here).arg("--config").arg(&config).args([
        "re-embed",
        "--rewrite-same-contract",
        "--session",
        SESSION,
        "--agent",
        AGENT,
    ]);
    let said = succeeded(run.output().expect("run lambo"));
    assert!(said.contains("could not be pinned again"), "{said}");
    assert!(said.contains("no pin today"), "{said}");
    let named: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    let [command] = named[..] else {
        panic!("one command: {said}");
    };

    for statement in ["DROP TRIGGER no_pin_insert", "DROP TRIGGER no_pin_update"] {
        sql(&database, statement).await;
    }
    for store in [&database, &other] {
        let lose_one = "UPDATE concepts SET embedding = NULL WHERE content = 'user schema'";
        sql(store, lose_one).await;
        assert_eq!(without_vector(store).await, 1, "test setup");
    }

    // The same directory and environment, as the report says.
    let mut shell = Command::new("/bin/sh");
    shell.current_dir(&here).args(["-c", command]);
    for (name, value) in common::lambo_command().get_envs() {
        match value {
            Some(value) => shell.env(name, value),
            None => shell.env_remove(name),
        };
    }
    let binary = Path::new(env!("CARGO_BIN_EXE_lambo"));
    shell.env("PATH", binary.parent().unwrap());
    let said = succeeded(shell.output().expect("run a shell"));
    assert!(said.contains("embedder canary pinned again"), "{said}");
    assert_eq!(without_vector(&database).await, 0, "{command}");
    assert_eq!(without_vector(&other).await, 1, "{command}");
}
