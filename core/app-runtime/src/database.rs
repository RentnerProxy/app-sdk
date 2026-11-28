use std::{
    env,
    error::Error,
    fmt,
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
};

use crate::secret::Secret;

/// The environment variable that names the private file with the app database URL. The platform
/// sets it only for apps that declare `data` with a database.
pub const DATABASE_URL_FILE_VARIABLE: &str = "RENTNERPROXY_APP_DATABASE_URL_FILE";
const MAX_URL_BYTES: u64 = 4096;

/// The connection of the app database, read from the URL file the platform provisions.
///
/// The platform creates the database for apps that declare `data`, runs the declared migrations
/// as a separate schema owner and connects the app as its runtime role. That role may only read
/// and change rows in the `app` schema, so schema changes belong in a migration.
///
/// This type chooses no database driver: pass its parts to the driver of your choice, for
/// example `tokio_postgres::Config::host_path` with [`AppDatabase::socket_directory`]. `Debug`
/// output redacts the password and the URL.
#[derive(Debug, Clone)]
pub struct AppDatabase {
    url: Secret,
    user: String,
    password: Secret,
    host: Option<String>,
    port: Option<u16>,
    database: String,
    socket_directory: Option<PathBuf>,
    max_connections: Option<u32>,
}

impl AppDatabase {
    /// Read the URL file named by `RENTNERPROXY_APP_DATABASE_URL_FILE`.
    ///
    /// # Errors
    ///
    /// Returns [`DatabaseError::Missing`] when the platform provides no database, and the
    /// errors of [`AppDatabase::read`].
    pub fn from_env() -> Result<Self, DatabaseError> {
        let path = env::var_os(DATABASE_URL_FILE_VARIABLE).ok_or(DatabaseError::Missing)?;
        Self::read(Path::new(&path))
    }

    /// Read a URL file of at most 4 KiB.
    ///
    /// # Errors
    ///
    /// Returns [`DatabaseError::Read`] for an unreadable file and [`DatabaseError::Invalid`]
    /// for an oversized file or an invalid URL.
    pub fn read(path: &Path) -> Result<Self, DatabaseError> {
        let mut bytes = Vec::new();
        File::open(path)
            .and_then(|file| file.take(MAX_URL_BYTES + 1).read_to_end(&mut bytes))
            .map_err(DatabaseError::Read)?;
        if bytes.len() as u64 > MAX_URL_BYTES {
            return Err(DatabaseError::Invalid);
        }
        let text = String::from_utf8(bytes).map_err(|_| DatabaseError::Invalid)?;
        Self::parse(text.trim())
    }

    /// Parse a `postgres://` or `postgresql://` URL such as
    /// `postgresql://role:password@localhost/role?socket=/run/rentnerproxy/app-db&max=4`.
    ///
    /// `socket`, or a `host` query value that starts with `/`, names the directory of the Unix
    /// socket. `max` is the pool size the platform allows. Other query parameters are ignored.
    /// Without a database name, the database is named like the role, as libpq does.
    ///
    /// # Errors
    ///
    /// Returns [`DatabaseError::Invalid`] for another scheme, a missing role, several hosts, or
    /// malformed hosts, escapes, ports and pool sizes.
    pub fn parse(url: &str) -> Result<Self, DatabaseError> {
        let rest = url
            .strip_prefix("postgresql://")
            .or_else(|| url.strip_prefix("postgres://"))
            .ok_or(DatabaseError::Invalid)?;
        let (location, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (authority, database) = location.split_once('/').unwrap_or((location, ""));
        let (credentials, address) = authority.rsplit_once('@').ok_or(DatabaseError::Invalid)?;
        let (user, password) = credentials.split_once(':').unwrap_or((credentials, ""));
        let (host, port) = match address.strip_prefix('[') {
            // An IPv6 literal keeps its colons inside the brackets.
            Some(literal) => {
                let (host, rest) = literal.split_once(']').ok_or(DatabaseError::Invalid)?;
                match rest {
                    "" => (host, None),
                    _ => (
                        host,
                        Some(rest.strip_prefix(':').ok_or(DatabaseError::Invalid)?),
                    ),
                }
            }
            None => match address.split_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (address, None),
            },
        };
        // Several hosts are no single host. An IPv6 address without brackets leaves no valid
        // port behind its first colon.
        if host.contains(',') {
            return Err(DatabaseError::Invalid);
        }
        let mut database = Self {
            url: Secret::new(url.to_owned()),
            user: decode(user)?,
            password: Secret::new(decode(password)?),
            host: (!host.is_empty()).then(|| decode(host)).transpose()?,
            port: port
                .map(|port| {
                    port.bytes()
                        .all(|byte| byte.is_ascii_digit())
                        .then(|| port.parse().ok())
                        .flatten()
                        .ok_or(DatabaseError::Invalid)
                })
                .transpose()?,
            database: decode(database)?,
            socket_directory: None,
            max_connections: None,
        };
        for parameter in query.split('&').filter(|parameter| !parameter.is_empty()) {
            let (name, value) = parameter.split_once('=').unwrap_or((parameter, ""));
            let value = decode(value)?;
            match name {
                "socket" => database.socket_directory = Some(value.into()),
                "host" if value.starts_with('/') => database.socket_directory = Some(value.into()),
                "max" => {
                    let size = value.parse::<u32>().ok().filter(|size| *size > 0);
                    database.max_connections = Some(size.ok_or(DatabaseError::Invalid)?);
                }
                _ => {}
            }
        }
        if database.user.is_empty() {
            return Err(DatabaseError::Invalid);
        }
        if database.database.is_empty() {
            database.database.clone_from(&database.user);
        }
        Ok(database)
    }

    /// The complete URL as the platform wrote it. It contains the password.
    pub fn url(&self) -> &str {
        self.url.expose()
    }

    /// The runtime role.
    pub fn user(&self) -> &str {
        &self.user
    }

    /// The password of the runtime role. Keep it out of logs.
    pub fn password(&self) -> &str {
        self.password.expose()
    }

    /// The host name of the URL authority. With a socket directory, connect through that
    /// directory instead.
    pub fn host(&self) -> Option<&str> {
        self.host.as_deref()
    }

    pub fn port(&self) -> Option<u16> {
        self.port
    }

    /// The database name.
    pub fn database(&self) -> &str {
        &self.database
    }

    /// The directory of the PostgreSQL Unix socket, which holds `.s.PGSQL.<port>`.
    pub fn socket_directory(&self) -> Option<&Path> {
        self.socket_directory.as_deref()
    }

    /// The largest pool the platform allows this app.
    pub fn max_connections(&self) -> Option<u32> {
        self.max_connections
    }
}

fn decode(text: &str) -> Result<String, DatabaseError> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'%' {
            let digits = bytes
                .get(index + 1..index + 3)
                .ok_or(DatabaseError::Invalid)?;
            let digit = |byte: u8| char::from(byte).to_digit(16).ok_or(DatabaseError::Invalid);
            // Two hex digits exactly: `u8::from_str_radix` would also accept a sign.
            let value = digit(digits[0])? * 16 + digit(digits[1])?;
            decoded.push(u8::try_from(value).map_err(|_| DatabaseError::Invalid)?);
            index += 3;
        } else {
            decoded.push(byte);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| DatabaseError::Invalid)
}

/// Why the app database cannot be used. The messages never contain the URL.
#[derive(Debug)]
#[non_exhaustive]
pub enum DatabaseError {
    /// The platform provides no app database.
    Missing,
    /// The URL file cannot be read.
    Read(io::Error),
    /// The URL file holds no valid PostgreSQL URL.
    Invalid,
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Missing => "The platform provides no app database",
            Self::Read(_) => "The app database URL cannot be read",
            Self::Invalid => "Invalid app database URL",
        })
    }
}

impl Error for DatabaseError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Read(error) => Some(error),
            _ => None,
        }
    }
}
