use crate::confirm::{Answer, Confirmer};
use crate::ctx::Ctx;
use crate::hash;
use crate::json::{self, Value};
use crate::plan::{now, short, Clock, Plan};
use crate::refusal::{Error, Result};
use crate::text::{quote, MINUTE};
use crate::time::Time;
use ring::signature::{UnparsedPublicKey, ED25519};
use std::collections::BTreeMap;

/// A yes that a person signed for one plan, maybe later and on another computer. It is bound to the hash of the plan, so it cannot serve for
/// another one, and the plan runs only once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Approval {
    /// The whole hash of the plan.
    pub plan: String,
    /// Names the key of the person.
    pub by: String,
    pub at: Time,
    pub expires: Time,
    pub signature: Vec<u8>,
}

/// The first line of what a person signs. It keeps a signature for something else from being an approval. The value is a part of the format,
/// so that every program that signs an approval works with it.
const DOMAIN: &str = "candor approval v1";

/// How much the clock of the person can be ahead of the clock here.
const MAX_AHEAD: i64 = 5 * MINUTE;

/// The public Ed25519 keys of the people whose approval counts, by name.
pub type Approvers = BTreeMap<String, Vec<u8>>;

impl Approval {
    /// Reads an approval, and refuses an unknown key, which is mostly a typing error.
    pub fn from_json(raw: &[u8]) -> Result<Approval> {
        let v = json::parse_bytes(raw)?;
        json::only(&v, &["plan", "by", "at", "expires", "signature"])?;
        let time = |key: &str| Time::parse(&v.read_str(key)?).ok_or_else(|| Error::Other(format!("the value of {key} is not a time")));
        let signature = hash::from_base64(&v.read_str("signature")?).ok_or_else(|| Error::other("the signature is not in base64"))?;
        Ok(Approval { plan: v.read_str("plan")?, by: v.read_str("by")?, at: time("at")?, expires: time("expires")?, signature })
    }

    /// The bytes that the signature covers: five lines with the domain, the plan, the name, and both times in UTC. A signer that holds its key
    /// elsewhere signs these bytes.
    pub fn message(&self) -> String {
        format!("{DOMAIN}\n{}\n{}\n{}\n{}\n", self.plan, self.by, self.at.rfc3339(), self.expires.rfc3339())
    }

    pub fn to_json(&self) -> Value {
        json::record([
            ("plan", Some((&self.plan).into())),
            ("by", Some((&self.by).into())),
            ("at", Some(self.at.rfc3339().into())),
            ("expires", Some(self.expires.rfc3339().into())),
            ("signature", Some(hash::to_base64(&self.signature).into())),
        ])
    }

    /// Refuses the values that the message cannot hold exactly.
    fn form(&self) -> Result<()> {
        let hash = self.plan.len() == 64 && self.plan.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let name = (1..=64).contains(&self.by.len()) && self.by.bytes().all(|b| b.is_ascii_alphanumeric() || b"._@-".contains(&b));
        Err(Error::other(if !hash {
            "the approval does not hold the whole hash of a plan"
        } else if !name {
            "the name in the approval is empty, or it has other characters than letters, digits and . _ @ -"
        } else if self.at.nanos != 0 || self.expires.nanos != 0 {
            "a time in the approval is not a whole second"
        } else {
            return Ok(());
        }))
    }
}

/// A [`Confirmer`] that takes a signed approval in place of a question.
pub struct ConfirmApproval {
    pub approval: Approval,
    pub approvers: Approvers,
    /// Replaces the time in tests.
    pub now: Option<Clock>,
}

impl Confirmer for ConfirmApproval {
    fn confirm(&self, _: &Ctx, p: &Plan) -> Result<Answer> {
        let a = &self.approval;
        a.form()?;
        let now = now(&self.now);
        if a.plan != p.hash {
            return Err(Error::Other(format!("the approval is for the plan {}", short(&a.plan))));
        }
        if now > a.expires {
            return Err(Error::Other(format!("the approval ended at {}", a.expires.rfc3339())));
        }
        if a.at > now.add(MAX_AHEAD) {
            return Err(Error::other("the approval is from the future; compare the clocks of both computers"));
        }
        let Some(key) = self.approvers.get(&a.by).filter(|k| k.len() == 32) else {
            return Err(Error::Other(format!("there is no public key for {} here", quote(&a.by))));
        };
        if UnparsedPublicKey::new(&ED25519, key).verify(a.message().as_bytes(), &a.signature).is_err() {
            return Err(Error::Other(format!("the signature is not from the key of {}, or the approval was changed", quote(&a.by))));
        }
        Ok(Answer::yes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::tests::{clock, plan, NOON};
    use crate::text::SECOND;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn key(seed: u8) -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap()
    }

    fn sign(a: &mut Approval, seed: u8) {
        a.signature = key(seed).sign(a.message().as_bytes()).as_ref().to_vec();
    }

    fn confirm(change: impl Fn(&mut Approval), at: Time) -> Result<Answer> {
        let p = plan();
        let mut a = Approval { plan: p.hash.clone(), by: "ana".into(), at: NOON, expires: NOON.add(10 * MINUTE), signature: vec![] };
        sign(&mut a, b'a');
        change(&mut a);
        let approval = Approval::from_json(json::indent(&a.to_json().encode()).as_bytes()).unwrap();
        assert_eq!(approval, Approval { at: a.at.whole(), expires: a.expires.whole(), ..a.clone() });
        let approvers = [("ana", key(b'a')), ("ben", key(b'b'))].map(|(n, k)| (n.to_string(), k.public_key().as_ref().to_vec()));
        let mut approvers = Approvers::from(approvers);
        approvers.insert("bad".into(), vec![1]);
        ConfirmApproval { approval: a, approvers, now: clock(at) }.confirm(&Ctx::background(), &p)
    }

    #[test]
    fn a_signed_yes() {
        for at in [NOON, NOON.add(10 * MINUTE), NOON.add(-4 * MINUTE)] {
            assert_eq!(confirm(|_| {}, at).unwrap(), Answer::yes());
        }
        type Case = (&'static str, fn(&mut Approval), Time, &'static str);
        let cases: [Case; 14] = [
            ("other plan", |a| a.plan = "0".repeat(64), NOON, "for the plan 000000000000"),
            ("short hash", |a| a.plan.truncate(12), NOON, "whole hash"),
            ("longer life", |a| a.expires = a.expires.add(MINUTE), NOON, "signature"),
            ("other time", |a| a.at = a.at.add(-SECOND), NOON, "signature"),
            ("part of a second", |a| a.expires = a.expires.add(1), NOON, "whole second"),
            ("name of another", |a| a.by = "ben".into(), NOON, "signature"),
            ("unknown name", |a| a.by = "zoe".into(), NOON, "no public key"),
            ("broken key", |a| a.by = "bad".into(), NOON, "no public key"),
            ("name with a line", |a| a.by = "ana\nx".into(), NOON, "name"),
            ("no signature", |a| a.signature.clear(), NOON, "signature"),
            ("other signature", |a| sign(a, b'b'), NOON, "signature"),
            ("another domain", |a| a.signature = key(b'a').sign(a.message().trim_start_matches("candor approval v1\n").as_bytes()).as_ref().to_vec(), NOON, "signature"),
            ("too old", |_| {}, NOON.add(11 * MINUTE), "ended at"),
            ("from later", |_| {}, NOON.add(-6 * MINUTE), "future"),
        ];
        for (name, change, at, cause) in cases {
            let e = confirm(change, at).unwrap_err();
            assert!(e.to_string().contains(cause), "{name}: {e}");
        }
        for bad in ["", "{} {}", r#"{"plan":"x","more":1}"#] {
            assert!(Approval::from_json(bad.as_bytes()).is_err());
        }
    }
}
