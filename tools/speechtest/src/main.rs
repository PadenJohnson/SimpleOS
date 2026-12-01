//! speechtest: Solon's reading aloud (src/speech) on the host PC.
//!
//!   cargo run --release --target <this computer> -- out.wav "Text to say." [--higher] [--slow]
//!       the text as a WAV file (16 kHz mono), and its sentences' sounds on standard output
//!   cargo run --release --target <this computer> -- --sounds "words"
//!       just the sounds each word gets
//!
//! tools/speechtest/check.sh makes a set of sentences and has an offline speech recogniser
//! (Vosk) write down what it hears, as a measure of how understandable the voice is.

extern crate alloc;

#[path = "../../../src/speech/mod.rs"]
#[allow(dead_code)]
mod speech;

fn wav(path: &str, pcm: &[i16], rate: u32) {
    let mut b = Vec::new();
    let data = pcm.len() as u32 * 2;
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in pcm {
        b.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--sounds") {
        for s in speech::prepare(&args[2..].join(" ")) {
            let mut line = String::new();
            for p in &s.phones {
                if p.word_start {
                    line.push_str(" | ");
                }
                line.push_str(speech::synth::PHONES[p.p as usize].code);
                if p.stress {
                    line.push('1');
                }
                line.push(' ');
            }
            println!("{}\n   {}", s.text, line);
        }
        return;
    }
    let out = &args[1];
    let text = &args[2];
    let mut v = if args.iter().any(|a| a == "--higher") { speech::Voice::HIGHER } else { speech::Voice::LOWER };
    if args.iter().any(|a| a == "--slow") {
        v.slow = 1.3;
    }
    if let Some(k) = args.iter().position(|a| a == "--rate") {
        v.slow = args[k + 1].parse().unwrap_or(1.0);
    }
    let t = std::time::Instant::now();
    let mut pcm = Vec::new();
    for s in speech::prepare(text) {
        pcm.extend(speech::synth::render(&s.phones, s.question, &v));
    }
    eprintln!("{} samples ({:.2} s of speech) in {:?}", pcm.len(), pcm.len() as f32 / 16000.0, t.elapsed());
    wav(out, &pcm, speech::synth::RATE);
}
