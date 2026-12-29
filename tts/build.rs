fn main() {
    println!("cargo::rerun-if-env-changed=PIPER_LIB");
    // Библиотека нужна только самой службе: разбор текста проверяется и без неё.
    if let Ok(dir) = std::env::var("PIPER_LIB") {
        println!("cargo::rustc-link-arg-bins=-L{dir}");
    }
    println!("cargo::rustc-link-arg-bins=-lpiper");
}
