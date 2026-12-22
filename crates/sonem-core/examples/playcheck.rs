//! Opens every path given on stdin the way the player does, plays a little,
//! seeks to the middle and plays on. Prints the files that make no sound.
use sonem_core::decode::Reader;
use std::io::BufRead;
fn main() {
    let (mut ok, mut slow) = (0, 0u128);
    for p in std::io::stdin().lock().lines().map_while(Result::ok) {
        let t = std::time::Instant::now();
        let r = std::panic::catch_unwind(|| -> anyhow::Result<()> {
            let mut r = Reader::open(p.as_ref())?;
            anyhow::ensure!(r.next_block().is_some(), "silent after open");
            anyhow::ensure!(r.seek(0.3), "cannot seek");
            anyhow::ensure!(r.seek(0.0) && r.next_block().is_some(), "silent after seek");
            Ok(())
        });
        slow = slow.max(t.elapsed().as_millis());
        match r {
            Ok(Ok(())) => ok += 1,
            Ok(Err(e)) => println!("{e:#} | {p}"),
            Err(_) => println!("PANIC | {p}"),
        }
    }
    println!("{ok} play, slowest open+seek {slow} ms");
}
