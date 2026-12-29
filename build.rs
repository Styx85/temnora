fn main() {
    glib_build_tools::compile_resources(&["data"], "data/tomela.gresource.xml", "tomela.gresource");
}
