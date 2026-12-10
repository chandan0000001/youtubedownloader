use std::fs::OpenOptions;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use protube_core::paths::protube_data_dir;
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
    let ip_path = tls_dir.join("protube-lan-ip.txt");
    let expected_ip = lan_ip
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| "none".to_string());

    if cert_path.exists() && key_path.exists() && ip_path.exists() {
        if let Ok(saved_ip) = std::fs::read_to_string(&ip_path) {
            if saved_ip.trim() == expected_ip {
                if let Ok(material) = build_config_from_pem_files(&cert_path, &key_path) {
                    return Ok(material);
                }
            }
        }
    }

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

    // Recreate key file atomically with strict 0600 permissions before writing private key material
    std::fs::remove_file(&key_path).ok();
    let mut key_opts = OpenOptions::new();
    key_opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        key_opts.mode(0o600);
    }
    let mut key_file = key_opts.open(&key_path)?;
    key_file.write_all(key_pair.serialize_pem().as_bytes())?;
    key_file.flush()?;

    std::fs::write(&cert_path, cert.pem())?;
    std::fs::write(&ip_path, expected_ip)?;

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
        let ip1: IpAddr = "192.168.1.42".parse().unwrap();
        let mat1 = generate_and_load_in_dir(&dir, Some(ip1)).unwrap();
        assert!(mat1.cert_path.exists());
        assert!(!mat1.sha256_fingerprint.is_empty());

        // Same LAN IP on restart reuses existing cert with identical fingerprint
        let mat2 = generate_and_load_in_dir(&dir, Some(ip1)).unwrap();
        assert_eq!(mat1.sha256_fingerprint, mat2.sha256_fingerprint);

        // Changed LAN IP regenerates cert for the new address
        let ip2: IpAddr = "192.168.1.99".parse().unwrap();
        let mat3 = generate_and_load_in_dir(&dir, Some(ip2)).unwrap();
        assert_ne!(mat1.sha256_fingerprint, mat3.sha256_fingerprint);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("protube-lan-key.pem"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        std::fs::remove_dir_all(&dir).ok();
    }
}
