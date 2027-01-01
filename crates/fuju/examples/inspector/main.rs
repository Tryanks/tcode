//! A request log with a virtual viewport and a separate detail editor.
//! All data is generated in memory. One view serves either host.
mod model;
mod view;

use fuju::prelude::*;
use model::Inspector;

#[cfg(feature = "remote-web")]
fn main() -> std::io::Result<()> {
    let server = fuju::remote::Server::start("127.0.0.1:0", "Request inspector", inspector)?;
    println!("{}", server.url());
    loop {
        std::thread::park()
    }
}

#[cfg(all(
    feature = "native",
    not(feature = "remote-web"),
    not(target_os = "android")
))]
fn main() -> Result<(), String> {
    fuju::native::run("Request inspector", inspector)
}

#[cfg(all(
    not(feature = "remote-web"),
    any(not(feature = "native"), target_os = "android")
))]
fn main() {
    let mut app = App::new(inspector);
    app.flush();
    let list = app.find("requests").unwrap();
    println!("{} requests", app.list_info(list).unwrap().count);
}

fn inspector(ui: &mut Ui) {
    let model = Inspector::new(ui);
    model.stream(ui);
    view::mount(ui, model);
}

#[cfg(test)]
mod tests;
