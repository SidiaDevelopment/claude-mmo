//! Creates the development TLS certificate used by the login service (HTTPS)
//! and the gateway (QUIC).
//!
//! Usage: `devcert [--force] [--out <dir>] [extra host or IP ...]`
//!
//! Writes `ca.pem` (the certificate clients must explicitly trust),
//! `server.pem` and `server.key` into the output directory (default `certs`).
//! The certificate is valid for `localhost`, `127.0.0.1`, `::1` and any extra
//! names given. The private key of the CA is thrown away after signing, so
//! nothing else can ever be signed with it.

use std::path::PathBuf;

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};

fn main() -> anyhow::Result<()> {
    let mut out = PathBuf::from("certs");
    let mut force = false;
    let mut hosts = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--force" => force = true,
            "--out" => {
                out = PathBuf::from(
                    args.next()
                        .ok_or_else(|| anyhow::anyhow!("--out needs a directory"))?,
                )
            }
            host => {
                if !hosts.iter().any(|h| h == host) {
                    hosts.push(host.to_string());
                }
            }
        }
    }

    let (ca_path, cert_path, key_path) = (
        out.join("ca.pem"),
        out.join("server.pem"),
        out.join("server.key"),
    );
    if !force && ca_path.exists() && cert_path.exists() && key_path.exists() {
        println!(
            "certificates already exist in {} (use --force to replace)",
            out.display()
        );
        return Ok(());
    }
    std::fs::create_dir_all(&out)?;

    let mut ca_params = CertificateParams::new(Vec::<String>::new())?;
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    ca_params
        .distinguished_name
        .push(DnType::CommonName, "MMO development CA");
    ca_params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    let ca_key = KeyPair::generate()?;
    let ca_cert = ca_params.self_signed(&ca_key)?;
    let issuer = Issuer::new(ca_params, ca_key);

    let mut params = CertificateParams::new(hosts.clone())?;
    params
        .distinguished_name
        .push(DnType::CommonName, "MMO development server");
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key = KeyPair::generate()?;
    let cert = params.signed_by(&key, &issuer)?;

    std::fs::write(&ca_path, ca_cert.pem())?;
    std::fs::write(&cert_path, cert.pem())?;
    std::fs::write(&key_path, key.serialize_pem())?;
    println!(
        "wrote {}, {}, {} for {}",
        ca_path.display(),
        cert_path.display(),
        key_path.display(),
        hosts.join(", ")
    );
    Ok(())
}
