use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};

#[derive(Clone)]
pub(crate) struct Signer(Vec<u8>);

impl Signer {
    pub(crate) fn new(key: Vec<u8>) -> Self {
        Self(key)
    }

    fn mac(&self, data: &str) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("HMAC accepts any key length");
        mac.update(data.as_bytes());
        mac
    }

    pub(crate) fn sign(&self, data: &str) -> String {
        encode(self.mac(data).finalize().into_bytes())
    }

    pub(crate) fn verify(&self, data: &str, sig: &str) -> bool {
        decode(sig).is_some_and(|signature| self.mac(data).verify_slice(&signature).is_ok())
    }
}

pub(crate) fn encode(bytes: impl AsRef<[u8]>) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn decode(value: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(value).ok()
}

pub(crate) fn random<const SIZE: usize>() -> Result<[u8; SIZE]> {
    let mut bytes = [0; SIZE];
    getrandom::fill(&mut bytes).map_err(Error::internal)?;
    Ok(bytes)
}

pub(crate) fn token() -> Result<String> {
    Ok(encode(random::<32>()?))
}

pub(crate) fn digest(value: &str) -> String {
    format!("{:x}", Sha256::digest(value))
}

#[cfg(test)]
mod tests {
    use super::Signer;

    #[test]
    fn hmac_sha256_matches_rfc_4231() {
        let signer = Signer::new(vec![0x0b; 20]);
        let signature = "sDRMYdjbOFNcqK_OrwvxK4gdwgDJgz2nJuk3bC4yz_c";
        assert_eq!(signer.sign("Hi There"), signature);
        assert!(signer.verify("Hi There", signature));
        assert!(!signer.verify("Hi there", signature));
        assert!(!signer.verify("Hi There", "invalid encoding"));
    }
}
