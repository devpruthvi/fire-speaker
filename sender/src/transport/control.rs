//! Control channel messages: one JSON object per UDP datagram. See docs/protocol.md.

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

#[derive(Serialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ToReceiver<'a> {
    Hello {
        v: u32,
        session: u32,
        sender: &'a str,
    },
    Format {
        session: u32,
        codec: &'a str,
        rate: u32,
        channels: u32,
        ptime_ms: u32,
        payload_type: u8,
        #[serde(skip_serializing_if = "Option::is_none")]
        latency_ms: Option<u32>,
    },
    Keepalive {
        session: u32,
        volume: f32,
        muted: bool,
    },
    Volume {
        session: u32,
        volume: f32,
        muted: bool,
    },
    Stop {
        session: u32,
    },
}

#[derive(Deserialize, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FromReceiver {
    Welcome(Welcome),
    FormatOk {
        session: u32,
    },
    Status(Status),
    Error {
        #[serde(default)]
        session: Option<i64>,
        message: String,
    },
    Stop {
        session: u32,
        #[serde(default)]
        reason: Option<String>,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Welcome {
    pub v: u32,
    pub session: u32,
    pub receiver: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub platform: String,
    pub codecs: Vec<String>,
    pub media_port: u16,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(default)]
pub struct Status {
    pub session: u32,
    /// False if the receiver has no stream format and needs `format` again.
    pub format: bool,
    pub state: String,
    pub buffer_ms: f64,
    pub target_ms: f64,
    pub jitter_ms: f64,
    pub output_ms: f64,
    pub received: u64,
    pub lost: u64,
    pub late: u64,
    pub underruns: u64,
    pub loss_pct: f64,
    pub drift_ppm: f64,
}

pub fn encode(message: &ToReceiver) -> Vec<u8> {
    serde_json::to_vec(message).expect("control messages always serialize")
}

pub fn decode(bytes: &[u8]) -> Option<FromReceiver> {
    serde_json::from_slice(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn hello_and_format_shape() {
        let hello: Value = serde_json::from_slice(&encode(&ToReceiver::Hello {
            v: 1,
            session: 7,
            sender: "pc",
        }))
        .unwrap();
        assert_eq!(
            hello,
            json!({"type": "hello", "v": 1, "session": 7, "sender": "pc"})
        );

        let format: Value = serde_json::from_slice(&encode(&ToReceiver::Format {
            session: 7,
            codec: "l16",
            rate: 48000,
            channels: 2,
            ptime_ms: 5,
            payload_type: 96,
            latency_ms: None,
        }))
        .unwrap();
        assert_eq!(format["type"], "format");
        assert!(format.get("latency_ms").is_none());
    }

    #[test]
    fn parses_receiver_messages() {
        let welcome =
            br#"{"type":"welcome","v":1,"session":7,"receiver":"Cube","model":"Amazon AFTGAZL",
            "platform":"fireos","codecs":["l16"],"media_port":5004}"#;
        match decode(welcome) {
            Some(FromReceiver::Welcome(w)) => {
                assert_eq!(w.receiver, "Cube");
                assert_eq!(w.media_port, 5004);
                assert_eq!(w.codecs, ["l16"]);
            }
            other => panic!("{other:?}"),
        }
        let status = br#"{"type":"status","session":7,"format":true,"buffer_ms":41.5}"#;
        assert!(
            matches!(decode(status), Some(FromReceiver::Status(s)) if s.format && s.buffer_ms == 41.5)
        );
        let error = br#"{"type":"error","session":-1,"message":"unknown session"}"#;
        assert!(matches!(
            decode(error),
            Some(FromReceiver::Error {
                session: Some(-1),
                ..
            })
        ));
        assert!(matches!(
            decode(br#"{"type":"future"}"#),
            Some(FromReceiver::Unknown)
        ));
        assert!(decode(b"not json").is_none());
    }
}
