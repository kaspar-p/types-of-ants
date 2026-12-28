//! Certificates from a test CA shaped like ant-notary's: a dotted name as the DNS name, its SPIFFE
//! ID as the URI, for servers and clients, in the files spiffe-helper writes.

use std::{io::Write, os::unix::fs::OpenOptionsExt, path::Path};

use ant_library::identity;
use openssl::{
    asn1::Asn1Time,
    bn::{BigNum, MsbOption},
    ec::{EcGroup, EcKey},
    hash::MessageDigest,
    nid::Nid,
    pkey::{PKey, Private},
    x509::{
        X509, X509NameBuilder,
        extension::{BasicConstraints, ExtendedKeyUsage, KeyUsage, SubjectAlternativeName},
    },
};
use tempfile::TempDir;

/// A CA shaped like ant-notary's, issuing identities' files as spiffe-helper writes them.
pub struct Ca {
    key: PKey<Private>,
    certificate: X509,
}

fn key() -> PKey<Private> {
    let group = EcGroup::from_curve_name(Nid::X9_62_PRIME256V1).unwrap();
    PKey::from_ec_key(EcKey::generate(&group).unwrap()).unwrap()
}

fn serial() -> openssl::asn1::Asn1Integer {
    let mut serial = BigNum::new().unwrap();
    serial.rand(127, MsbOption::MAYBE_ZERO, false).unwrap();
    serial.to_asn1_integer().unwrap()
}

impl Ca {
    /// The root's certificate, DER.
    pub fn root_der(&self) -> Vec<u8> {
        self.certificate.to_der().unwrap()
    }

    pub fn new(name: &str) -> Self {
        let key = key();
        let mut subject = X509NameBuilder::new().unwrap();
        subject.append_entry_by_nid(Nid::COMMONNAME, name).unwrap();
        let subject = subject.build();
        let mut builder = X509::builder().unwrap();
        builder.set_version(2).unwrap();
        builder.set_serial_number(&serial()).unwrap();
        builder.set_subject_name(&subject).unwrap();
        builder.set_issuer_name(&subject).unwrap();
        builder.set_pubkey(&key).unwrap();
        builder
            .set_not_before(&Asn1Time::days_from_now(0).unwrap())
            .unwrap();
        builder
            .set_not_after(&Asn1Time::days_from_now(1).unwrap())
            .unwrap();
        builder
            .append_extension(BasicConstraints::new().critical().ca().build().unwrap())
            .unwrap();
        builder
            .append_extension(
                KeyUsage::new()
                    .critical()
                    .key_cert_sign()
                    .crl_sign()
                    .build()
                    .unwrap(),
            )
            .unwrap();
        builder.sign(&key, MessageDigest::sha256()).unwrap();
        Ca {
            key,
            certificate: builder.build(),
        }
    }

    /// An identity's files, as spiffe-helper writes them, for the dotted `name`.
    pub fn issue(&self, name: &str) -> TempDir {
        let dir = TempDir::new().unwrap();
        self.issue_into(name, dir.path());
        dir
    }

    pub fn issue_into(&self, name: &str, dir: &Path) {
        let key = key();
        let mut subject = X509NameBuilder::new().unwrap();
        subject.append_entry_by_nid(Nid::COMMONNAME, name).unwrap();
        let mut builder = X509::builder().unwrap();
        builder.set_version(2).unwrap();
        builder.set_serial_number(&serial()).unwrap();
        builder.set_subject_name(&subject.build()).unwrap();
        builder
            .set_issuer_name(self.certificate.subject_name())
            .unwrap();
        builder.set_pubkey(&key).unwrap();
        builder
            .set_not_before(&Asn1Time::days_from_now(0).unwrap())
            .unwrap();
        builder
            .set_not_after(&Asn1Time::days_from_now(1).unwrap())
            .unwrap();
        builder
            .append_extension(
                KeyUsage::new()
                    .critical()
                    .digital_signature()
                    .key_agreement()
                    .build()
                    .unwrap(),
            )
            .unwrap();
        builder
            .append_extension(
                ExtendedKeyUsage::new()
                    .server_auth()
                    .client_auth()
                    .build()
                    .unwrap(),
            )
            .unwrap();
        let san = SubjectAlternativeName::new()
            .dns(name)
            .uri(&identity::spiffe_id(name))
            .build(&builder.x509v3_context(Some(&self.certificate), None))
            .unwrap();
        builder.append_extension(san).unwrap();
        builder.sign(&self.key, MessageDigest::sha256()).unwrap();

        let mut chain = builder.build().to_pem().unwrap();
        chain.extend(self.certificate.to_pem().unwrap());
        std::fs::write(dir.join(identity::CERTIFICATE_FILE), chain).unwrap();
        // 0600, as spiffe-helper writes it: Postgres refuses a key others can read.
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(dir.join(identity::KEY_FILE))
            .and_then(|mut file| file.write_all(&key.private_key_to_pem_pkcs8().unwrap()))
            .unwrap();
        std::fs::write(
            dir.join(identity::ROOTS_FILE),
            self.certificate.to_pem().unwrap(),
        )
        .unwrap();
    }
}
