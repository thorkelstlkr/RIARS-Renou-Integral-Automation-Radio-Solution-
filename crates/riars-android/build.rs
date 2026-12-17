fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // cpal brings oboe, in C++. Android has no C++ library of its own: put it inside.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        println!("cargo:rustc-link-lib=c++_static");
        println!("cargo:rustc-link-lib=c++abi");
        // Without this a missing symbol only shows as a crash on the phone.
        println!("cargo:rustc-cdylib-link-arg=-Wl,-z,defs");
    }
}
