use std::{fs, path::Path};

use rentnerproxy_app_runtime::{AppDatabase, DatabaseError};

const PLATFORM_URL: &str =
    "postgresql://app_20001:s3cr3t-Pa55@localhost/app_20001?socket=/run/rentnerproxy/app-db&max=4";

#[test]
fn the_platform_url_names_role_database_socket_and_pool() {
    let database = AppDatabase::parse(PLATFORM_URL).unwrap();
    assert_eq!(database.user(), "app_20001");
    assert_eq!(database.password(), "s3cr3t-Pa55");
    assert_eq!(database.host(), Some("localhost"));
    assert_eq!(database.port(), None);
    assert_eq!(database.database(), "app_20001");
    assert_eq!(
        database.socket_directory(),
        Some(Path::new("/run/rentnerproxy/app-db"))
    );
    assert_eq!(database.max_connections(), Some(4));
    assert_eq!(database.url(), PLATFORM_URL);
}

#[test]
fn debug_output_redacts_the_password_and_url() {
    let debug = format!("{:?}", AppDatabase::parse(PLATFORM_URL).unwrap());
    assert!(!debug.contains("s3cr3t"));
    assert!(debug.contains("app_20001"));
}

#[test]
fn escapes_ports_ipv6_hosts_and_host_sockets_are_understood() {
    let database = AppDatabase::parse(
        "postgres://us%40er:p%3Ass@[::1]:5433/my%20db?host=%2Ftmp%2Fpg&sslmode=disable",
    )
    .unwrap();
    assert_eq!(database.user(), "us@er");
    assert_eq!(database.password(), "p:ss");
    assert_eq!(database.host(), Some("::1"));
    assert_eq!(database.port(), Some(5433));
    assert_eq!(database.database(), "my db");
    assert_eq!(database.socket_directory(), Some(Path::new("/tmp/pg")));
    assert_eq!(database.max_connections(), None);

    let unnamed = AppDatabase::parse("postgresql://role:secret@localhost/").unwrap();
    assert_eq!(unnamed.database(), "role");

    let tcp =
        AppDatabase::parse("postgresql://role@db.internal:5432/role?host=db.internal").unwrap();
    assert_eq!(tcp.password(), "");
    assert_eq!(tcp.socket_directory(), None);
}

#[test]
fn other_schemes_and_malformed_urls_are_invalid() {
    for url in [
        "mysql://role:secret@localhost/role",
        "postgresql://localhost/role",
        "postgresql://:secret@localhost/role",
        "postgresql://role:secret@localhost:port/role",
        "postgresql://role:secret@[::1/role",
        "postgresql://role:secret@localhost/role?max=0",
        "postgresql://role:secret@localhost/role?max=many",
        "postgresql://ro%zzle:secret@localhost/role",
        "postgresql://ro%ffle:secret@localhost/role",
        "postgresql://ro%+1le:secret@localhost/role",
        "postgresql://role:secret@h1:5432,h2:5433/role",
        "postgresql://role:secret@h1,h2/role",
        "postgresql://role:secret@::1/role",
        "postgresql://role:secret@localhost:+5432/role",
    ] {
        assert!(
            matches!(AppDatabase::parse(url), Err(DatabaseError::Invalid)),
            "{url}"
        );
    }
}

#[test]
fn the_url_file_is_trimmed_and_bounded() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("database-url");
    fs::write(&file, format!("{PLATFORM_URL}\n")).unwrap();
    assert_eq!(AppDatabase::read(&file).unwrap().url(), PLATFORM_URL);
    fs::write(&file, format!("{PLATFORM_URL}{}", " ".repeat(4096))).unwrap();
    assert!(matches!(
        AppDatabase::read(&file),
        Err(DatabaseError::Invalid)
    ));
    let missing = directory.path().join("missing");
    assert!(matches!(
        AppDatabase::read(&missing),
        Err(DatabaseError::Read(_))
    ));
}
