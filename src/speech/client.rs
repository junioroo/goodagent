//! Sends a WAV to the local NeMo-Speech server's `/audio/transcriptions` and returns the text.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde_json::Value;

use crate::config::SpeechSettings;

const TIMEOUT: Duration = Duration::from_secs(60);
const BOUNDARY: &str = "goodagent-speech-boundary";

pub fn transcribe(settings: &SpeechSettings, wav: &[u8]) -> Result<String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(TIMEOUT)
        .build()?;
    let response = client
        .post(endpoint(settings))
        .header(
            "Content-Type",
            format!("multipart/form-data; boundary={BOUNDARY}"),
        )
        .body(body(&fields(settings), wav))
        .send()
        .context("could not reach the local speech server")?;
    let status = response.status();
    let text = response.text().unwrap_or_default();
    if !status.is_success() {
        bail!("speech server error {status}: {}", text.trim());
    }
    transcript(&text)
}

fn endpoint(settings: &SpeechSettings) -> String {
    format!("{}/audio/transcriptions", settings.base_url())
}

fn fields(settings: &SpeechSettings) -> Vec<(&'static str, String)> {
    let mut fields = vec![("response_format", "json".to_string())];
    if !settings.language.trim().is_empty() {
        fields.push(("language", settings.language.trim().to_string()));
    }
    fields
}

/// A multipart form with the text fields and the audio as `file`.
fn body(fields: &[(&str, String)], wav: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

/// The `text` of a JSON reply, or the reply itself when the server sent plain text.
fn transcript(reply: &str) -> Result<String> {
    match serde_json::from_str::<Value>(reply) {
        Ok(json) => json["text"]
            .as_str()
            .map(|text| text.trim().to_string())
            .context("the speech server's reply has no text"),
        Err(_) => Ok(reply.trim().to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_go_to_the_local_port() {
        let settings = SpeechSettings {
            engine_port: 9000,
            ..Default::default()
        };
        assert_eq!(
            endpoint(&settings),
            "http://127.0.0.1:9000/v1/audio/transcriptions"
        );
    }

    #[test]
    fn the_form_holds_the_language_when_set_and_the_audio() {
        let settings = SpeechSettings {
            language: "en".into(),
            ..Default::default()
        };
        let body = String::from_utf8_lossy(&body(&fields(&settings), b"RIFF")).into_owned();
        assert!(body.contains("name=\"language\"\r\n\r\nen\r\n"));
        assert!(body.contains("filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF"));
        assert!(body.ends_with(&format!("--{BOUNDARY}--\r\n")));
        let without = fields(&SpeechSettings::default());
        assert!(without.iter().all(|(name, _)| *name != "language"));
    }

    #[test]
    fn replies_give_their_text() {
        assert_eq!(
            transcript(r#"{"text":" hello there "}"#).unwrap(),
            "hello there"
        );
        assert_eq!(transcript("plain words\n").unwrap(), "plain words");
        assert!(transcript(r#"{"error":"x"}"#).is_err());
    }
}
