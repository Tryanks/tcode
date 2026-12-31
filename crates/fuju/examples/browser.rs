mod shared;

fn main() -> std::io::Result<()> {
    let server = fuju::remote::Server::start("127.0.0.1:0", "Field notes", shared::notes)?;
    println!("{}", server.url());
    loop {
        std::thread::park()
    }
}
