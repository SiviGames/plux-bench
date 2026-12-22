#[cfg(windows)]
fn main() -> std::process::ExitCode {
    plux_bench::win::console::main()
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    eprintln!("plux-bench measures Windows programs and runs on Windows only.");
    std::process::ExitCode::FAILURE
}
