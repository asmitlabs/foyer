fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/foyer.ico");
        res.set("ProductName", "Foyer");
        res.set("CompanyName", "Asmit Labs");
        res.set("FileDescription", "Foyer by Asmit Labs");
        res.compile().expect("failed to embed Windows resources");
    }
}
