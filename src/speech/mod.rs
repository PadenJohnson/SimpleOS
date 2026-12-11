//! Reading aloud: English text to speech, all inside Theos (no internet, no voice files).
//! `text` turns writing into sentences of sounds (with `rules`, the 1976 Navy letter-to-sound
//! rules, and `words`, the exceptions), `synth` makes the sound.

pub mod ipa;
pub mod rules;
pub mod vits;
pub mod synth;
pub mod text;
pub mod words;

pub use synth::Voice;
#[allow(unused_imports)]
pub use text::Sentence;
