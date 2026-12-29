//! Opens PKCS#12 files, also those with the weak encryption of old
//! exports.
//!
//! Many programs encrypted the certificates in a `.p12` file with 40-bit
//! RC2.  OpenSSL only offers that in its "legacy" provider.  Loading this
//! provider the usual way would make RC2, RC4 and DES available to the
//! whole process, so also for decrypting mail, where such a cipher must
//! stay an error.  So PKCS#12 files get a library context of their own,
//! and nothing that belongs to it leaves this module.

use std::ffi::{c_char, c_int, c_long};
use std::ptr;
use std::sync::OnceLock;

use foreign_types::ForeignType;
use openssl::error::ErrorStack;
use openssl::lib_ctx::LibCtx;
use openssl::nid::Nid;
use openssl::pkcs12::Pkcs12;
use openssl::pkey::{PKey, Private};
use openssl::provider::Provider;
use openssl::x509::X509;
use zeroize::Zeroizing;

unsafe extern "C" {
    /// Not in `openssl-sys`.  Part of the public API since OpenSSL 3.0.
    fn PKCS12_init_ex(
        mode: c_int,
        ctx: *mut openssl_sys::OSSL_LIB_CTX,
        propq: *const c_char,
    ) -> *mut openssl_sys::PKCS12;
}

/// What a PKCS#12 file contains.
pub(crate) struct Contents {
    pub private_key: Option<PKey<Private>>,
    pub leaf: Option<X509>,
    pub chain: Vec<X509>,
}

/// The library context for PKCS#12 files, with its providers.
struct Context {
    lib: LibCtx,
    /// Unloaded on drop, so they stay here.
    _providers: Vec<Provider>,
}

impl Context {
    /// The one instance.  It lives as long as the process, so no OpenSSL
    /// object can outlive it.
    fn get() -> Result<&'static Self, ErrorStack> {
        static CONTEXT: OnceLock<Context> = OnceLock::new();
        if let Some(context) = CONTEXT.get() {
            return Ok(context);
        }
        let context = Self::new()?;
        Ok(CONTEXT.get_or_init(|| context))
    }

    fn new() -> Result<Self, ErrorStack> {
        openssl::init();
        let lib = LibCtx::new()?;
        let mut providers = vec![Provider::load(Some(&lib), "default")?];
        // Our own OpenSSL build always has it.  One from the system may
        // not, and can still open every file with modern encryption.
        match Provider::load(Some(&lib), "legacy") {
            Ok(legacy) => providers.push(legacy),
            Err(e) => tracing::warn!("PKCS#12 files with old encryption can't be opened: {e}"),
        }
        Ok(Self {
            lib,
            _providers: providers,
        })
    }

    /// `Pkcs12::from_der`, but the result works with this context.
    fn read(&'static self, der: &[u8]) -> Result<Pkcs12, ErrorStack> {
        let len = der.len().min(c_long::MAX as usize) as c_long;
        let mut data = der.as_ptr();
        // SAFETY: the context lives as long as the process, and `data` and
        // `len` describe `der`.  `d2i_PKCS12` fills the empty structure,
        // which keeps its context.  If it fails, it frees the structure
        // and sets `p12` to null.
        // nosemgrep: rust.lang.security.unsafe-usage.unsafe-usage
        unsafe {
            let mut p12 = PKCS12_init_ex(Nid::PKCS7_DATA.as_raw(), self.lib.as_ptr(), ptr::null());
            if p12.is_null() || openssl_sys::d2i_PKCS12(&mut p12, &mut data, len).is_null() {
                return Err(ErrorStack::get());
            }
            Ok(Pkcs12::from_ptr(p12))
        }
    }
}

/// Decrypt a DER-encoded PKCS#12 file.
pub(crate) fn open(der: &[u8], passphrase: &str) -> Result<Contents, ErrorStack> {
    let parsed = Context::get()?.read(der)?.parse2(passphrase)?;

    // Keys and certificates remember the context they were read in, so
    // read them again in the normal one.
    let private_key = parsed
        .pkey
        .map(|key| {
            let der = Zeroizing::new(key.private_key_to_pkcs8()?);
            PKey::private_key_from_pkcs8(&der)
        })
        .transpose()?;
    let in_normal_context = |cert: X509| X509::from_der(&cert.to_der()?);
    Ok(Contents {
        private_key,
        leaf: parsed.cert.map(in_normal_context).transpose()?,
        chain: parsed
            .ca
            .into_iter()
            .flatten()
            .map(in_normal_context)
            .collect::<Result<_, _>>()?,
    })
}
