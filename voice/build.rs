fn main() {
    println!("cargo::rerun-if-changed=src/whisper.c");
    let lib = pkg_config::Config::new()
        .atleast_version("1.8")
        .probe("whisper")
        .expect("нужен whisper.cpp: в Alpine это пакеты whisper.cpp-dev и libggml-dev");
    cc::Build::new()
        .file("src/whisper.c")
        .includes(lib.include_paths)
        .flag("-std=c11")
        .warnings_into_errors(true)
        .compile("agos_whisper");
    // После нашей библиотеки: она ссылается на whisper и ggml.
    println!("cargo::rustc-link-lib=whisper");
    println!("cargo::rustc-link-lib=ggml");
}
