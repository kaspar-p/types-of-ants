use std::error::Error;
use std::fmt;

// Like ant_library::errors::chain: printing one error alone, as Display, is what it's for.
fn chain(e: &(dyn Error + 'static)) -> String {
    let mut text = (e as &dyn fmt::Display).to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        text = format!("{text}: {}", c as &dyn fmt::Display);
        cause = c.source();
    }
    text
}

#[derive(Debug, thiserror::Error)]
enum Wrapped {
    #[error("reading: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug)]
struct Handwritten;

impl fmt::Display for Handwritten {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("handwritten")
    }
}

impl Error for Handwritten {}

fn main() {
    let io = std::io::Error::other("leaf");
    let wrapped = Wrapped::from(std::io::Error::other("leaf"));
    let boxed: Box<dyn Error + Send + Sync> = Box::new(Handwritten);
    let any = anyhow::anyhow!("leaf").context("outer");
    let message = String::from("not an error");

    // Each drops the causes.
    println!("{io}");
    println!("{}", wrapped);
    println!("{io:#}");
    println!("{}", &&wrapped);
    println!("{boxed}");
    println!("{any}");
    let _ = format!("outer: {any}");
    let _ = anyhow::anyhow!("outer: {io}");
    let _ = io.to_string();
    let _ = any.to_string();

    // Each keeps them, or prints no error.
    println!("{any:#}");
    println!("{}", chain(&io));
    println!("{}", chain(boxed.as_ref()));
    println!("{io:?} {any:?}");
    println!("{message}");
    let _ = message.to_string();
}
