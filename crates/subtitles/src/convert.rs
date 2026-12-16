//! SRT/ASS → WebVTT text conversion.

use mariner_types::subtitle::SubtitleFormat;

/// Errors from native conversion.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConvertError {
    /// The format has no native converter (bitmap subtitles, unknown codecs).
    #[error("unsupported subtitle format for native conversion: {0:?}")]
    Unsupported(SubtitleFormat),
}

/// Convert a text subtitle document to WebVTT. `format` is the *source* format:
/// SRT and ASS/SSA are converted, WebVTT is normalized (a missing header is
/// added), and bitmap or unknown formats error.
pub fn to_webvtt(format: SubtitleFormat, input: &str) -> Result<String, ConvertError> {
    match format {
        SubtitleFormat::Srt => Ok(srt_to_vtt(input)),
        SubtitleFormat::Ass => Ok(ass_to_vtt(input)),
        SubtitleFormat::Vtt => Ok(ensure_vtt_header(input)),
        SubtitleFormat::Bitmap | SubtitleFormat::Unsupported => {
            Err(ConvertError::Unsupported(format))
        }
    }
}

fn normalize_newlines(input: &str) -> String {
    input.replace("\r\n", "\n").replace('\r', "\n")
}

/// SRT → WebVTT: keep cue timing (`,` → `.`) and payload lines, drop the
/// numeric index lines, add the `WEBVTT` header.
fn srt_to_vtt(input: &str) -> String {
    let text = normalize_newlines(input);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::from("WEBVTT\n\n");
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim();
        if line.contains("-->") {
            out.push_str(&line.replace(',', "."));
            out.push('\n');
            i += 1;
            while i < lines.len() && !lines[i].trim().is_empty() {
                out.push_str(lines[i]);
                out.push('\n');
                i += 1;
            }
            out.push('\n');
        } else {
            i += 1;
        }
    }
    out
}

/// ASS/SSA → WebVTT: read `[Events]` `Dialogue:` rows, strip override tags,
/// convert `H:MM:SS.cc` timestamps and `\N` breaks.
fn ass_to_vtt(input: &str) -> String {
    let text = normalize_newlines(input);
    let mut out = String::from("WEBVTT\n\n");
    let mut in_events = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_events = trimmed.eq_ignore_ascii_case("[Events]");
            continue;
        }
        if !in_events {
            continue;
        }
        let Some(rest) = trimmed.strip_prefix("Dialogue:") else {
            continue;
        };
        // Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
        let fields: Vec<&str> = rest.splitn(10, ',').map(str::trim).collect();
        if fields.len() < 10 {
            continue;
        }
        let (Some(start), Some(end)) = (ass_time(fields[1]), ass_time(fields[2])) else {
            continue;
        };
        let cue = strip_override_tags(fields[9])
            .replace("\\N", "\n")
            .replace("\\n", "\n");
        out.push_str(&format!("{start} --> {end}\n{cue}\n\n"));
    }
    out
}

fn ass_time(raw: &str) -> Option<String> {
    let (hms, cs) = raw.split_once('.')?;
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3 {
        return None;
    }
    let h: u32 = parts[0].trim().parse().ok()?;
    let m: u32 = parts[1].trim().parse().ok()?;
    let s: u32 = parts[2].trim().parse().ok()?;
    let centis: u32 = cs.trim().parse().ok()?;
    // The ASS centiseconds field is two digits (0–99); reject anything larger
    // rather than overflow/wrap the millisecond math.
    if centis >= 100 {
        return None;
    }
    Some(format!("{h:02}:{m:02}:{s:02}.{:03}", centis * 10))
}

fn strip_override_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth: u32 = 0;
    for c in text.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

fn ensure_vtt_header(input: &str) -> String {
    if input.trim_start().starts_with("WEBVTT") {
        normalize_newlines(input)
    } else {
        format!("WEBVTT\n\n{}", normalize_newlines(input))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srt_converts_timestamps_and_payload() {
        let srt = "1\n00:00:01,000 --> 00:00:03,000\nHello world\n\n2\n00:00:04,500 --> 00:00:05,000\nSecond\n";
        let vtt = to_webvtt(SubtitleFormat::Srt, srt).expect("convert");
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.000"));
        assert!(vtt.contains("Hello world"));
        assert!(vtt.contains("00:00:04.500 --> 00:00:05.000"));
        assert!(!vtt.contains("\n1\n"), "numeric index lines are dropped");
    }

    #[test]
    fn ass_converts_dialogue_with_tags_and_breaks() {
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,{\\i1}Line one\\NLine two\n";
        let vtt = to_webvtt(SubtitleFormat::Ass, ass).expect("convert");
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.500"));
        assert!(vtt.contains("Line one\nLine two"));
        assert!(!vtt.contains("{\\i1}"), "override tags stripped");
    }

    #[test]
    fn vtt_input_is_passed_through_with_header() {
        let vtt = to_webvtt(SubtitleFormat::Vtt, "00:00.000 --> 00:02.000\nHi\n").expect("convert");
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("Hi"));
    }

    #[test]
    fn unsupported_format_errors() {
        let err = to_webvtt(SubtitleFormat::Unsupported, "x").expect_err("err");
        assert!(matches!(err, ConvertError::Unsupported(_)));
    }

    #[test]
    fn srt_crlf_input_is_normalized() {
        let srt = "1\r\n00:00:01,000 --> 00:00:03,000\r\nHi\r\n\r\n";
        let vtt = to_webvtt(SubtitleFormat::Srt, srt).expect("convert");
        assert!(vtt.starts_with("WEBVTT"));
        assert!(vtt.contains("00:00:01.000 --> 00:00:03.000"));
        assert!(!vtt.contains('\r'));
    }
}
