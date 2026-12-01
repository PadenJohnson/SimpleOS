//! Reading aloud: English text to speech, all inside Solon (no internet, no voice files).
//! `text` turns writing into sentences of sounds (with `rules`, the 1976 Navy letter-to-sound
//! rules, and `words`, the exceptions), `synth` makes the sound.

pub mod rules;
pub mod synth;
pub mod text;
pub mod words;

pub use synth::Voice;
pub use text::{prepare, Sentence};
