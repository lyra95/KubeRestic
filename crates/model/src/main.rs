use recovery::RecoveryModel;
use stateright::Model;

// The fixture loader fails immediately on malformed fixtures.
#[expect(clippy::unwrap_used)]
mod cluster;
mod recovery;
#[cfg(test)]
mod tests;

fn main() -> std::io::Result<()> {
    let model = RecoveryModel::new()?;
    println!("Model explorer at http://127.0.0.1:3001");
    model.checker().serve("127.0.0.1:3001");
    Ok(())
}
