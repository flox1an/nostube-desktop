//! NIP-77. Each connection owns isolated, bounded reconciliation snapshots.
//! No transfer or upload occurs here; a client requests missing events via REQ.
use super::{Store, socket::parse_filter};
use negentropy::{Id, Negentropy, NegentropyStorageVector};
use nostr_database::NostrDatabase;
use serde_json::{Value, json};
use std::collections::HashMap;

const MAX_ITEMS: usize = 20000;
const INVALID: &str = "invalid: invalid negentropy message";
type Session = Negentropy<'static, NegentropyStorageVector>;

#[derive(Default)]
pub(super) struct Sessions(HashMap<String, Session>);

impl Sessions {
    pub async fn handle(&mut self, db: &Store, id: &str, parts: &[Value]) -> Option<Value> {
        let opening = parts[0] == "NEG-OPEN";
        if parts[0] == "NEG-CLOSE" {
            self.0.remove(id);
            return None;
        }
        if opening {
            self.0.remove(id);
        }
        match self.reconcile(db, id, parts, opening).await {
            Ok(message) => Some(json!(["NEG-MSG", id, message])),
            Err(reason) => {
                self.0.remove(id);
                Some(json!(["NEG-ERR", id, reason]))
            }
        }
    }

    async fn reconcile(
        &mut self,
        db: &Store,
        id: &str,
        parts: &[Value],
        opening: bool,
    ) -> Result<String, &'static str> {
        if id.is_empty() || id.chars().count() > 64 || parts.len() != if opening { 4 } else { 3 } {
            return Err(INVALID);
        }
        let hex = parts.last().and_then(Value::as_str).ok_or(INVALID)?;
        if hex.is_empty() || !hex.len().is_multiple_of(2) {
            return Err(INVALID);
        }
        let mut bytes = vec![0; hex.len() / 2];
        faster_hex::hex_decode(hex.as_bytes(), &mut bytes).map_err(|_| INVALID)?;
        if opening {
            if self.0.len() >= 4 {
                return Err("rate-limited: too many reconciliation sessions");
            }
            let mut f = parse_filter(&parts[2]).ok_or(INVALID)?;
            f.limit = Some(
                parts[2]["limit"]
                    .as_u64()
                    .unwrap_or(u64::MAX)
                    .min(MAX_ITEMS as u64 + 1) as usize,
            );
            let items = db
                .negentropy_items(f)
                .await
                .map_err(|_| "error: snapshot unavailable")?;
            if items.len() > MAX_ITEMS {
                return Err("rate-limited: narrow the time range");
            }
            let mut index = NegentropyStorageVector::with_capacity(items.len());
            for (event, ts) in items {
                index
                    .insert(ts.as_secs(), Id::from_byte_array(event.to_bytes()))
                    .map_err(|_| INVALID)?;
            }
            index.seal().map_err(|_| INVALID)?;
            self.0.insert(
                id.into(),
                Negentropy::owned(index, 60000).map_err(|_| INVALID)?,
            );
        }
        let session = self
            .0
            .get_mut(id)
            .ok_or("invalid: unknown reconciliation session")?;
        session
            .reconcile(&bytes)
            .map(|v| faster_hex::hex_string(&v))
            .map_err(|_| INVALID)
    }
}
