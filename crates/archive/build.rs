// SQLCipher's bundled LibTomCrypt provider works with Windows MSVC and cross
// builds. Compile both libraries from the same pinned upstream source archive.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let root = sqlcipher_src::source_dir();
    let mut provider = cc::Build::new();
    provider
        .include(root.join(sqlcipher_src::LIBTOMCRYPT_INCLUDE_DIR))
        .warnings(false);
    for flag in [
        "LTC_NOTHING",
        "LTC_RIJNDAEL",
        "LTC_CBC_MODE",
        "LTC_HASH_HELPERS",
        "LTC_HMAC",
        "LTC_SHA512",
        "LTC_SHA256",
        "LTC_SHA1",
        "LTC_FORTUNA",
        "LTC_RNG_GET_BYTES",
        "LTC_PKCS_5",
        "LTC_DEVRANDOM",
        "LTC_TRY_URANDOM_FIRST",
    ] {
        provider.define(flag, None);
    }
    provider
        .clone()
        .file(root.join(sqlcipher_src::SOURCE_FILE))
        .define("SQLITE_CORE", None)
        .define("SQLITE_DEFAULT_FOREIGN_KEYS", "1")
        .define("SQLITE_ENABLE_API_ARMOR", None)
        .define("SQLITE_ENABLE_COLUMN_METADATA", None)
        .define("SQLITE_THREADSAFE", "1")
        .define("SQLITE_USE_URI", None)
        .define("SQLITE_TEMP_STORE", "2")
        .define("SQLITE_HAS_CODEC", None)
        // Statically linked. The game plugin owns its Windows entry point.
        .define("SQLCIPHER_OMIT_DLLMAIN", None)
        .define("SQLCIPHER_CRYPTO_LIBTOMCRYPT", None)
        .define("SQLITE_EXTRA_INIT", "sqlcipher_extra_init")
        .define("SQLITE_EXTRA_SHUTDOWN", "sqlcipher_extra_shutdown")
        .define("HAVE_STDINT_H", "1")
        .compile("sqlcipher");

    provider.define("LTC_SOURCE", None);
    for source in sqlcipher_src::LIBTOMCRYPT_SOURCES {
        if [
            "/misc/crypt/",
            "/misc/pkcs5/",
            "/misc/zeromem",
            "/misc/compare_testvector",
            "/misc/burn_stack",
            "/misc/mem_neq",
            "/misc/error_to_string",
            "/modes/cbc/",
            "/mac/hmac/",
            "/hashes/helper/",
            "/hashes/sha",
            "/ciphers/aes/",
            "/prngs/fortuna",
            "/prngs/rng_get_bytes",
        ]
        .iter()
        .any(|part| source.contains(part))
        {
            provider.file(root.join(source));
        }
    }
    provider.compile("tomcrypt");
    println!("cargo:rustc-link-lib=advapi32");
}
