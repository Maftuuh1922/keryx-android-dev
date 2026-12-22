use std::io;
fn main() {
    if std::env::args_os().len()!=1 {
        eprintln!("usage: keryx-render-session (binary stdin/stdout)");
        std::process::exit(2);
    }
    if let Err(err)=keryx_render_rust::service::serve(io::stdin().lock(),io::stdout().lock()) {
        eprintln!("keryx-render-session: {err}");
        std::process::exit(1);
    }
}
