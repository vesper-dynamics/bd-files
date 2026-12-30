fn main() {
    // Link against the system-maintained libarchive shared library.
    println!("cargo:rustc-link-lib=archive");
}
