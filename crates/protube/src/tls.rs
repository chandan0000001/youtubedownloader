use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use protube_core::migration::protube_data_dir;
use rcgen::{CertificateParams, DnType, KeyPair, SanType};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::ServerConfig;
use sha2::{Digest, Sha256};

pub struct TlsMaterial {
    pub server_config: Arc<ServerConfig>,
    pub cert_path: PathBuf,
    pub sha256_fingerprint: String,
}

pub fn ensure_crypto_provider() {
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
}

pub fn load_or_generate_tls_config(
    custom_cert: Option<&Path>,
    custom_key: Option<&Path>,
    lan_ip: Option<IpAddr>,
) -> Result<TlsMaterial> {
    ensure_crypto_provider();
    if let (Some(cert_p), Some(key_p)) = (custom_cert, custom_key) {
        return build_config_from_pem_files(cert_p, key_p);
    }

    let tls_dir = protube_data_dir().join("tls");
    generate_and_load_in_dir(&tls_dir, lan_ip)
}

pub fn generate_and_load_in_dir(tls_dir: &Path, lan_ip: Option<IpAddr>) -> Result<TlsMaterial> {
    ensure_crypto_provider();
    std::fs::create_dir_all(tls_dir)?;
    let cert_path = tls_dir.join("protube-lan-cert.pem");
    let key_path = tls_dir.join("protube-lan-key.pem");

    let mut params = CertificateParams::new(vec!["localhost".to_string()])?;
    params
        .distinguished_name
        .push(DnType::CommonName, "ProTube Local LAN");
    params
        .subject_alt_names
        .push(SanType::IpAddress(IpAddr::from([127, 0, 0, 1])));
    params
        .subject_alt_names
        .push(SanType::IpAddress(IpAddr::from([0, 0, 0, 0, 0, 0, 0, 1])));
    if let Some(ip) = lan_ip {
        params.subject_alt_names.push(SanType::IpAddress(ip));
    }

    let key_pair = KeyPair::generate()?;
    let cert = params.self_signed(&key_pair)?;

    std::fs::write(&cert_path, cert.pem())?;
    std::fs::write(&key_path, key_pair.serialize_pem())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&key_path, std::fs::Permissions::from_mode(0o600)).ok();
    }

    build_config_from_pem_files(&cert_path, &key_path)
}

fn build_config_from_pem_files(cert_path: &Path, key_path: &Path) -> Result<TlsMaterial> {
    ensure_crypto_provider();
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(cert_path)
        .with_context(|| format!("read TLS certificate {:?}", cert_path))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if certs.is_empty() {
        anyhow::bail!("No certificates found in {:?}", cert_path);
    }

    let key = PrivateKeyDer::from_pem_file(key_path)
        .with_context(|| format!("read TLS private key {:?}", key_path))?;

    let digest = Sha256::digest(certs[0].as_ref());
    let fingerprint = digest
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":");

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut cfg = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

    Ok(TlsMaterial {
        server_config: Arc::new(cfg),
        cert_path: cert_path.to_path_buf(),
        sha256_fingerprint: fingerprint,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_and_build_tls_config() {
        let dir = std::env::temp_dir().join(format!(
            "protube_tls_{}",
            crate::auth::generate_random_hex(8)
        ));
        let mat = generate_and_load_in_dir(&dir, Some("192.168.1.42".parse().unwrap())).unwrap();
        assert!(mat.cert_path.exists());
        assert!(!mat.sha256_fingerprint.is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }
}
