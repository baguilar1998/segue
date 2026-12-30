fn main() -> Result<(), slint_build::CompileError> {
    // Segue draws its own controls. The style only supplies the list's
    // scrolling, so name one instead of following the computer's settings.
    // The tests find controls by name, which needs the debug information.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("fluent-dark".into())
        .with_debug_info(true);
    slint_build::compile_with_config("ui/screen.slint", config)
}
