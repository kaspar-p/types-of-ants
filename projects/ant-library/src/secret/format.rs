//! What a secret holds, one type per `AnthillSecretFormat`: the only place each is parsed or
//! written. A caller names the format it reads a secret as:
//!
//! ```rs
//! let tek = load_secret("ant_archive_tek")?.parse::<format::Bytes32>()?;
//! ```
//!
//! and `ah tool secret create` refuses a value that isn't its anthill.json's format, through
//! [`validate`].

use std::fmt;

use anthill_manifest::AnthillSecretFormat;
use anyhow::{anyhow, bail, ensure, Context};
use base64ct::{Base64, Encoding};
use subtle::ConstantTimeEq;

use crate::crypto::make_token_hash;

/// A secret's value as one of the formats.
pub trait Format: Sized {
    const FORMAT: AnthillSecretFormat;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error>;
}

/// Whether `bytes` are a value of `format`, by the format's own parser.
pub fn validate(format: AnthillSecretFormat, bytes: &[u8]) -> Result<(), anyhow::Error> {
    match format {
        AnthillSecretFormat::Text => Text::parse(bytes).map(drop),
        AnthillSecretFormat::Bytes32 => Bytes32::parse(bytes).map(drop),
        AnthillSecretFormat::UserHash => UserHashes::parse(bytes).map(drop),
        AnthillSecretFormat::UserPassword => UserPassword::parse(bytes).map(drop),
        AnthillSecretFormat::HostUserPassword => HostUserPasswords::parse(bytes).map(drop),
        AnthillSecretFormat::AliasKey => AliasKeys::parse(bytes).map(drop),
        AnthillSecretFormat::PemCertificate => PemCertificate::parse(bytes).map(drop),
        AnthillSecretFormat::PemPrivateKey => PemPrivateKey::parse(bytes).map(drop),
        AnthillSecretFormat::ConsulConfig => ConsulConfig::parse(bytes).map(drop),
    }
}

fn utf8(bytes: &[u8]) -> Result<&str, anyhow::Error> {
    std::str::from_utf8(bytes).context("not UTF-8")
}

/// The lines that aren't blank, trimmed.
fn lines(bytes: &[u8]) -> Result<impl Iterator<Item = &str>, anyhow::Error> {
    Ok(utf8(bytes)?
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty()))
}

/// One value on one line, like a password or a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text(pub String);

impl Format for Text {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::Text;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        let text = utf8(bytes)?.trim();
        ensure!(!text.is_empty(), "empty");
        ensure!(!text.contains('\n'), "more than one line");
        Ok(Text(text.to_string()))
    }
}

/// Exactly 32 bytes, as they are, like an AES-256 key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bytes32(pub [u8; 32]);

impl Format for Bytes32 {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::Bytes32;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        let key = bytes
            .try_into()
            .map_err(|_| anyhow!("{} bytes, not 32", bytes.len()))?;
        Ok(Bytes32(key))
    }
}

/// The namespace a user without namespaces may use: every blob ant-archive stores.
pub const MAIN: &str = "main";

/// One user a server lets in: `user:base64(sha256(password))[:namespace,...]`. Without
/// namespaces the user may use `main`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserHash {
    pub user: String,
    pub hash: String,
    pub namespaces: Vec<String>,
}

impl UserHash {
    pub fn new(user: &str, password: &str, namespaces: Vec<String>) -> Self {
        UserHash {
            user: user.to_string(),
            hash: make_token_hash(password),
            namespaces,
        }
    }

    fn password_matches(&self, password: &str) -> bool {
        bool::from(
            self.hash
                .as_bytes()
                .ct_eq(make_token_hash(password).as_bytes()),
        )
    }

    pub fn grants(&self, namespace: &str) -> bool {
        self.namespaces.iter().any(|n| n == namespace)
    }
}

impl fmt::Display for UserHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.user, self.hash)?;
        if self.namespaces != [MAIN] {
            write!(f, ":{}", self.namespaces.join(","))?;
        }
        Ok(())
    }
}

/// How a client logs in: `user:password`, on one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPassword {
    pub user: String,
    pub password: String,
}

impl Format for UserPassword {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::UserPassword;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        let mut all = lines(bytes)?;
        let line = all.next().ok_or_else(|| anyhow!("empty"))?;
        ensure!(all.next().is_none(), "more than one line");
        let (user, password) = line
            .split_once(':')
            .ok_or_else(|| anyhow!("not user:password"))?;
        Ok(UserPassword {
            user: user.to_string(),
            password: password.to_string(),
        })
    }
}

/// How a client logs in to one host: `host:user:password`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostUserPassword {
    pub host: String,
    pub user: String,
    pub password: String,
}

impl fmt::Display for HostUserPassword {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.host, self.user, self.password)
    }
}

/// A key by name: `alias:base64(32 bytes)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AliasKey {
    pub alias: String,
    pub key: [u8; 32],
}

/// One line of a format that holds one per line.
pub trait Line: Sized {
    const FORMAT: AnthillSecretFormat;

    fn parse_line(line: &str) -> Result<Self, anyhow::Error>;
}

impl Line for UserHash {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::UserHash;

    fn parse_line(line: &str) -> Result<Self, anyhow::Error> {
        // base64 has no ':', so a line is at most 3 fields.
        let mut fields = line.splitn(3, ':');
        let user = fields.next().unwrap_or_default();
        let hash = fields
            .next()
            .filter(|hash| !hash.is_empty())
            .ok_or_else(|| anyhow!("not user:hash"))?;
        let namespaces = match fields.next() {
            Some(names) => names.split(',').map(str::to_string).collect(),
            None => vec![MAIN.to_string()],
        };
        Ok(UserHash {
            user: user.to_string(),
            hash: hash.to_string(),
            namespaces,
        })
    }
}

impl Line for HostUserPassword {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::HostUserPassword;

    fn parse_line(line: &str) -> Result<Self, anyhow::Error> {
        let mut fields = line.splitn(3, ':');
        match (fields.next(), fields.next(), fields.next()) {
            (Some(host), Some(user), Some(password)) if !password.is_empty() => {
                Ok(HostUserPassword {
                    host: host.to_string(),
                    user: user.to_string(),
                    password: password.to_string(),
                })
            }
            _ => bail!("not host:user:password"),
        }
    }
}

impl Line for AliasKey {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::AliasKey;

    fn parse_line(line: &str) -> Result<Self, anyhow::Error> {
        let (alias, b64) = line
            .split_once(':')
            .ok_or_else(|| anyhow!("not alias:base64"))?;
        let decoded = Base64::decode_vec(b64).map_err(|e| anyhow!("not base64: {e}"))?;
        Ok(AliasKey {
            alias: alias.to_string(),
            key: Bytes32::parse(&decoded)?.0,
        })
    }
}

/// A format of one [`Line`] per line, blank lines skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lines<T>(pub Vec<T>);

impl<T: Line> Format for Lines<T> {
    const FORMAT: AnthillSecretFormat = T::FORMAT;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        lines(bytes)?
            .enumerate()
            .map(|(i, line)| T::parse_line(line).with_context(|| format!("line {}", i + 1)))
            .collect::<Result<_, _>>()
            .map(Lines)
    }
}

impl<T: fmt::Display> fmt::Display for Lines<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for line in &self.0 {
            writeln!(f, "{line}")?;
        }
        Ok(())
    }
}

/// Who a server lets in.
pub type UserHashes = Lines<UserHash>;

impl UserHashes {
    pub fn find(&self, user: &str, password: &str) -> Option<&UserHash> {
        self.0
            .iter()
            .find(|u| u.user == user && u.password_matches(password))
    }

    /// The user whose password this is, for a caller known only by a token.
    pub fn by_password(&self, password: &str) -> Option<&UserHash> {
        self.0.iter().find(|u| u.password_matches(password))
    }
}

/// How a client logs in to each host.
pub type HostUserPasswords = Lines<HostUserPassword>;

impl HostUserPasswords {
    pub fn for_host(&self, host: &str) -> Option<&HostUserPassword> {
        self.0.iter().find(|line| line.host == host)
    }
}

/// Keys by name.
pub type AliasKeys = Lines<AliasKey>;

/// A PEM certificate chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PemCertificate(pub String);

impl Format for PemCertificate {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::PemCertificate;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        let pem = utf8(bytes)?;
        ensure!(
            pem.contains("-----BEGIN CERTIFICATE-----")
                && pem.contains("-----END CERTIFICATE-----"),
            "not a PEM certificate"
        );
        Ok(PemCertificate(pem.to_string()))
    }
}

/// A PEM private key, of any algorithm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PemPrivateKey(pub String);

impl Format for PemPrivateKey {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::PemPrivateKey;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        let pem = utf8(bytes)?;
        let marked = |edge: &str| {
            pem.lines()
                .any(|line| line.starts_with(edge) && line.ends_with("PRIVATE KEY-----"))
        };
        ensure!(
            marked("-----BEGIN ") && marked("-----END "),
            "not a PEM private key"
        );
        Ok(PemPrivateKey(pem.to_string()))
    }
}

/// A Consul agent's HCL config, holding its gossip `encrypt` key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsulConfig(pub String);

impl Format for ConsulConfig {
    const FORMAT: AnthillSecretFormat = AnthillSecretFormat::ConsulConfig;

    fn parse(bytes: &[u8]) -> Result<Self, anyhow::Error> {
        let config = utf8(bytes)?;
        ensure!(
            config
                .lines()
                .any(|line| line.trim_start().starts_with("encrypt")),
            "no encrypt key"
        );
        Ok(ConsulConfig(config.to_string()))
    }
}

#[cfg(test)]
mod test {
    use anthill_manifest::AnthillSecretFormat;

    use super::{
        validate, AliasKeys, Bytes32, ConsulConfig, Format, HostUserPassword, HostUserPasswords,
        Lines, PemCertificate, PemPrivateKey, Text, UserHash, UserHashes, UserPassword, MAIN,
    };

    fn namespaces(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    // sha256("test-password"), base64.
    const TEST_PASSWORD_HASH: &str = "xjiDP2m7+zwmevoKdENIEkNrjwioH9Jjxr5ocd5PEmU=";

    #[test]
    fn text_is_trimmed() {
        assert_eq!(Text::parse(b"  hunter2\n").unwrap().0, "hunter2");
    }

    #[test]
    fn text_refuses_empty() {
        assert!(Text::parse(b"\n").is_err());
    }

    #[test]
    fn text_refuses_two_lines() {
        assert!(Text::parse(b"one\ntwo\n").is_err());
    }

    #[test]
    fn bytes_32_takes_exactly_32_bytes() {
        assert_eq!(Bytes32::parse(&[7u8; 32]).unwrap().0, [7u8; 32]);
        assert!(Bytes32::parse(&[7u8; 31]).is_err());
        assert!(Bytes32::parse(&[7u8; 33]).is_err());
    }

    #[test]
    fn user_hash_without_namespaces_is_written_and_read_as_main() {
        let line = UserHash::new("user", "test-password", namespaces(&[MAIN]));

        assert_eq!(line.to_string(), format!("user:{TEST_PASSWORD_HASH}"));
        let read = UserHashes::parse(line.to_string().as_bytes()).unwrap();
        assert!(read.0[0].grants(MAIN));
        assert!(!read.0[0].grants(".sys-bootstrap"));
    }

    #[test]
    fn user_hash_with_namespaces_grants_only_them() {
        let line = UserHash::new("backups", "test-password", namespaces(&[".sys-bootstrap"]));

        assert_eq!(
            line.to_string(),
            format!("backups:{TEST_PASSWORD_HASH}:.sys-bootstrap")
        );
        let read = UserHashes::parse(line.to_string().as_bytes()).unwrap();
        assert!(read.0[0].grants(".sys-bootstrap"));
        assert!(!read.0[0].grants(MAIN));
    }

    #[test]
    fn user_hashes_read_what_they_wrote() {
        let written = Lines(vec![
            UserHash::new("a", "one", namespaces(&[MAIN])),
            UserHash::new("b", "two", namespaces(&[".sys-bootstrap", MAIN])),
        ]);

        assert_eq!(
            UserHashes::parse(written.to_string().as_bytes()).unwrap(),
            written
        );
    }

    #[test]
    fn user_hashes_skip_blank_lines() {
        let read =
            UserHashes::parse(format!("\nuser:{TEST_PASSWORD_HASH}\n\n").as_bytes()).unwrap();

        assert_eq!(read.0.len(), 1);
    }

    #[test]
    fn user_hashes_refuse_a_line_without_a_hash() {
        assert!(UserHashes::parse(b"user").is_err());
    }

    #[test]
    fn user_hashes_find_a_user_by_password() {
        let read = UserHashes::parse(format!("user:{TEST_PASSWORD_HASH}").as_bytes()).unwrap();

        assert_eq!(read.find("user", "test-password").unwrap().user, "user");
        assert!(read.find("user", "wrong-password").is_none());
        assert!(read.find("other", "test-password").is_none());
    }

    /// A database hand knows its caller only by its token.
    #[test]
    fn user_hashes_find_a_user_by_password_alone() {
        let read = UserHashes::parse(format!("ah:{TEST_PASSWORD_HASH}").as_bytes()).unwrap();

        assert_eq!(read.by_password("test-password").unwrap().user, "ah");
        assert!(read.by_password("wrong-password").is_none());
    }

    #[test]
    fn user_password_is_one_line() {
        let read = UserPassword::parse(b"user:pass:word\n").unwrap();

        assert_eq!(read.user, "user");
        assert_eq!(read.password, "pass:word");
        assert!(UserPassword::parse(b"user").is_err());
        assert!(UserPassword::parse(b"a:b\nc:d").is_err());
    }

    #[test]
    fn host_user_passwords_read_what_they_wrote() {
        let written = Lines(vec![
            HostUserPassword {
                host: "antworker003".to_string(),
                user: "ant-archive-username-oh".to_string(),
                password: "one".to_string(),
            },
            HostUserPassword {
                host: "hisbaan01".to_string(),
                user: "ant-archive-username-b7".to_string(),
                password: "two".to_string(),
            },
        ]);

        let read = HostUserPasswords::parse(written.to_string().as_bytes()).unwrap();
        assert_eq!(read, written);
        assert_eq!(read.for_host("hisbaan01").unwrap().password, "two");
        assert!(read.for_host("alex01").is_none());
    }

    #[test]
    fn host_user_passwords_refuse_a_line_without_a_password() {
        assert!(HostUserPasswords::parse(b"antworker003:user").is_err());
    }

    #[test]
    fn alias_keys_decode_32_byte_keys() {
        let read = AliasKeys::parse(
            b"kek-1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=\nkek-2:AgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgI=\n",
        )
        .unwrap();

        assert_eq!(read.0.len(), 2);
        assert_eq!(read.0[0].alias, "kek-1");
        assert_eq!(read.0[1].key, [2u8; 32]);
    }

    #[test]
    fn alias_keys_refuse_a_key_that_isnt_32_bytes() {
        assert!(AliasKeys::parse(b"kek-1:AQEB").is_err());
        assert!(AliasKeys::parse(b"kek-1:not base64!").is_err());
    }

    #[test]
    fn pem_certificate_needs_its_markers() {
        let pem = "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
        assert!(PemCertificate::parse(pem.as_bytes()).is_ok());
        assert!(PemCertificate::parse(b"MIIB").is_err());
    }

    #[test]
    fn pem_private_key_needs_its_markers() {
        let pem = "-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----\n";
        let ec = "-----BEGIN EC PRIVATE KEY-----\nMHc\n-----END EC PRIVATE KEY-----\n";
        assert!(PemPrivateKey::parse(pem.as_bytes()).is_ok());
        assert!(PemPrivateKey::parse(ec.as_bytes()).is_ok());
        assert!(PemPrivateKey::parse(b"-----BEGIN CERTIFICATE-----\n").is_err());
    }

    #[test]
    fn consul_config_needs_an_encrypt_key() {
        assert!(ConsulConfig::parse(b"encrypt = \"c2VjcmV0\"\n").is_ok());
        assert!(ConsulConfig::parse(b"datacenter = \"typesofants\"\n").is_err());
    }

    #[test]
    fn validate_parses_by_the_declared_format() {
        assert!(validate(AnthillSecretFormat::Text, b"hunter2").is_ok());
        assert!(validate(AnthillSecretFormat::Bytes32, b"hunter2").is_err());
        assert!(validate(AnthillSecretFormat::UserHash, b"user").is_err());
    }
}
