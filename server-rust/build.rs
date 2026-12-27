//! Link the demo as the reference host demos are linked: not position
//! independent, so the variables' addresses fit XCP's 32 bits and match the
//! ELF file, and with the `xcp_symbols` records kept.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo::rustc-link-arg-bins=-no-pie");
        println!("cargo::rustc-link-arg-bins=-Wl,-z,nostart-stop-gc");
    }
    // A Windows image keeps its link addresses, below 4 GiB, only when asked.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        for arg in [
            "/BASE:0x10000000",
            "/DYNAMICBASE:NO",
            "/HIGHENTROPYVA:NO",
            "/IGNORE:4281",
        ] {
            println!("cargo::rustc-link-arg-bins={arg}");
        }
    }
}
