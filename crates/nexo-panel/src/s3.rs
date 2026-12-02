//! Externer Backup-Speicher (S3-kompatibel: AWS, Hetzner Object Storage, Backblaze B2, Wasabi, MinIO …).
//!
//! Nur das Panel kennt die Zugangsdaten. Nodes bekommen ausschließlich zeitlich begrenzte,
//! signierte Links für genau ein Objekt bzw. einen Teil davon (AWS Signature V4).

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug)]
pub struct S3 {
    /// z. B. `https://fsn1.your-objectstorage.com` oder `https://s3.eu-central-1.amazonaws.com`
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    /// `https://host/bucket/key` (true) statt `https://bucket.host/key`
    pub path_style: bool,
}

fn hmac(key: &[u8], data: &str) -> Vec<u8> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC");
    m.update(data.as_bytes());
    m.finalize().into_bytes().to_vec()
}

fn sha_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

/// URI-Kodierung nach AWS-Regeln (unreservierte Zeichen bleiben, `/` optional).
pub fn uri_encode(s: &str, slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) || (!slash && b == b'/') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

impl S3 {
    /// (Schema, Host, Pfad) für einen Objektschlüssel.
    fn target(&self, key: &str) -> Result<(String, String, String)> {
        let (scheme, rest) = self.endpoint.trim_end_matches('/').split_once("://").ok_or_else(|| anyhow!("Endpunkt braucht https://"))?;
        let host = rest.split('/').next().unwrap_or(rest).to_string();
        let key_path = if key.is_empty() { String::new() } else { format!("/{}", uri_encode(key, false)) };
        Ok(if self.path_style {
            (scheme.to_string(), host, format!("/{}{key_path}", uri_encode(&self.bucket, true)))
        } else {
            (scheme.to_string(), format!("{}.{host}", self.bucket), if key_path.is_empty() { "/".into() } else { key_path })
        })
    }

    fn scope(&self, date: &str) -> String {
        format!("{date}/{}/s3/aws4_request", self.region)
    }

    fn signing_key(&self, date: &str) -> Vec<u8> {
        let k = hmac(format!("AWS4{}", self.secret_key).as_bytes(), date);
        let k = hmac(&k, &self.region);
        let k = hmac(&k, "s3");
        hmac(&k, "aws4_request")
    }

    fn canonical_query(query: &[(String, String)]) -> String {
        let mut q: Vec<(String, String)> = query.iter().map(|(k, v)| (uri_encode(k, true), uri_encode(v, true))).collect();
        q.sort();
        q.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("&")
    }

    /// Vorab signierter Link (nur `host` signiert, Inhalt nicht) – gültig `expires` Sekunden.
    pub fn presign(&self, method: &str, key: &str, extra: &[(&str, String)], expires: u64, now: DateTime<Utc>) -> Result<String> {
        let (scheme, host, path) = self.target(key)?;
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date = now.format("%Y%m%d").to_string();
        let mut query: Vec<(String, String)> = vec![
            ("X-Amz-Algorithm".into(), "AWS4-HMAC-SHA256".into()),
            ("X-Amz-Credential".into(), format!("{}/{}", self.access_key, self.scope(&date))),
            ("X-Amz-Date".into(), amz_date.clone()),
            ("X-Amz-Expires".into(), expires.to_string()),
            ("X-Amz-SignedHeaders".into(), "host".into()),
        ];
        query.extend(extra.iter().map(|(k, v)| (k.to_string(), v.clone())));
        let cq = Self::canonical_query(&query);
        let canonical = format!("{method}\n{path}\n{cq}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
        let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{}\n{}", self.scope(&date), sha_hex(canonical.as_bytes()));
        let sig = hex::encode(hmac(&self.signing_key(&date), &to_sign));
        Ok(format!("{scheme}://{host}{path}?{cq}&X-Amz-Signature={sig}"))
    }

    /// Kopfzeilen-signierte Anfrage (für Verwaltungsaufrufe des Panels).
    #[allow(clippy::too_many_arguments)]
    fn sign_headers(&self, method: &str, path: &str, host: &str, query: &[(String, String)], headers: &[(&str, String)], payload_hash: &str, now: DateTime<Utc>) -> String {
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let date = now.format("%Y%m%d").to_string();
        let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_lowercase(), v.trim().to_string())).collect();
        h.push(("host".into(), host.into()));
        h.sort();
        let canonical_headers: String = h.iter().map(|(k, v)| format!("{k}:{v}\n")).collect();
        let signed: String = h.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(";");
        let canonical = format!("{method}\n{path}\n{}\n{canonical_headers}\n{signed}\n{payload_hash}", Self::canonical_query(query));
        let to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{}\n{}", self.scope(&date), sha_hex(canonical.as_bytes()));
        let sig = hex::encode(hmac(&self.signing_key(&date), &to_sign));
        format!("AWS4-HMAC-SHA256 Credential={}/{},SignedHeaders={signed},Signature={sig}", self.access_key, self.scope(&date))
    }

    async fn call(&self, method: reqwest::Method, key: &str, query: &[(&str, &str)], body: Vec<u8>) -> Result<(u16, String)> {
        let (scheme, host, path) = self.target(key)?;
        let now = Utc::now();
        let query: Vec<(String, String)> = query.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let payload_hash = sha_hex(&body);
        let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
        let auth = self.sign_headers(method.as_str(), &path, &host, &query, &[("x-amz-content-sha256", payload_hash.clone()), ("x-amz-date", amz_date.clone())], &payload_hash, now);
        let cq = Self::canonical_query(&query);
        let url = if cq.is_empty() { format!("{scheme}://{host}{path}") } else { format!("{scheme}://{host}{path}?{cq}") };
        let resp = http()
            .request(method, url)
            .header("x-amz-content-sha256", payload_hash)
            .header("x-amz-date", amz_date)
            .header("authorization", auth)
            .body(body)
            .send()
            .await
            .context("Speicher nicht erreichbar")?;
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        Ok((status, text))
    }

    fn fail(status: u16, body: &str) -> anyhow::Error {
        let code = xml_tag(body, "Code").unwrap_or_default();
        let msg = xml_tag(body, "Message").unwrap_or_default();
        anyhow!("Speicher antwortet {status} {code} {msg}")
    }

    /// Verbindung und Rechte prüfen: Testobjekt schreiben und wieder löschen.
    pub async fn test(&self, prefix: &str) -> Result<()> {
        let key = format!("{prefix}nexoforge-test-{}", Utc::now().timestamp());
        let (st, body) = self.call(reqwest::Method::PUT, &key, &[], b"ok".to_vec()).await?;
        if !(200..300).contains(&st) {
            return Err(Self::fail(st, &body));
        }
        self.delete(&key).await
    }

    /// Kleines Objekt hochladen (z. B. Datenbank-Backup des Panels).
    pub async fn put(&self, key: &str, data: Vec<u8>) -> Result<()> {
        let (st, body) = self.call(reqwest::Method::PUT, key, &[], data).await?;
        if !(200..300).contains(&st) {
            return Err(Self::fail(st, &body));
        }
        Ok(())
    }

    /// Objektschlüssel unter einem Präfix (bis 1000).
    pub async fn list(&self, prefix: &str) -> Result<Vec<String>> {
        let (st, body) = self.call(reqwest::Method::GET, "", &[("list-type", "2"), ("prefix", prefix), ("max-keys", "1000")], vec![]).await?;
        if !(200..300).contains(&st) {
            return Err(Self::fail(st, &body));
        }
        let mut out = Vec::new();
        let mut rest = body.as_str();
        while let Some(i) = rest.find("<Key>") {
            let after = &rest[i + 5..];
            let Some(j) = after.find("</Key>") else { break };
            out.push(after[..j].to_string());
            rest = &after[j..];
        }
        Ok(out)
    }

    pub async fn create_multipart(&self, key: &str) -> Result<String> {
        let (st, body) = self.call(reqwest::Method::POST, key, &[("uploads", "")], vec![]).await?;
        if !(200..300).contains(&st) {
            return Err(Self::fail(st, &body));
        }
        xml_tag(&body, "UploadId").ok_or_else(|| anyhow!("Speicher lieferte keine UploadId"))
    }

    pub async fn complete_multipart(&self, key: &str, upload_id: &str, etags: &[String]) -> Result<()> {
        let mut xml = String::from("<CompleteMultipartUpload>");
        for (i, e) in etags.iter().enumerate() {
            let e = e.replace(['<', '>', '&'], "");
            xml.push_str(&format!("<Part><PartNumber>{}</PartNumber><ETag>{e}</ETag></Part>", i + 1));
        }
        xml.push_str("</CompleteMultipartUpload>");
        let (st, body) = self.call(reqwest::Method::POST, key, &[("uploadId", upload_id)], xml.into_bytes()).await?;
        // Fehler können auch mit 200 kommen (S3-Eigenheit).
        if !(200..300).contains(&st) || body.contains("<Error>") {
            return Err(Self::fail(st, &body));
        }
        Ok(())
    }

    pub async fn abort_multipart(&self, key: &str, upload_id: &str) -> Result<()> {
        let (st, body) = self.call(reqwest::Method::DELETE, key, &[("uploadId", upload_id)], vec![]).await?;
        if !(200..300).contains(&st) && st != 404 {
            return Err(Self::fail(st, &body));
        }
        Ok(())
    }

    pub async fn delete(&self, key: &str) -> Result<()> {
        let (st, body) = self.call(reqwest::Method::DELETE, key, &[], vec![]).await?;
        if !(200..300).contains(&st) && st != 404 {
            return Err(Self::fail(st, &body));
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let ok_host = |h: &str| !h.is_empty() && h.len() <= 253 && h.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
        let (scheme, host, _) = self.target("")?;
        if scheme != "https" && scheme != "http" {
            bail!("Endpunkt muss mit https:// beginnen");
        }
        if !ok_host(&host) {
            bail!("Endpunkt ungültig");
        }
        if self.bucket.is_empty() || self.bucket.len() > 63 || !self.bucket.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b)) {
            bail!("Bucket-Name: a–z, 0–9, . und -");
        }
        if self.region.is_empty() || self.region.len() > 40 || !self.region.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            bail!("Region ungültig (z. B. eu-central-1, fsn1, us-east-1)");
        }
        if self.access_key.is_empty() || self.secret_key.is_empty() {
            bail!("Zugangsschlüssel angeben");
        }
        Ok(())
    }
}

fn http() -> &'static reqwest::Client {
    static C: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    C.get_or_init(|| reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(10)).timeout(std::time::Duration::from_secs(120)).build().expect("HTTP-Client"))
}

fn xml_tag(body: &str, tag: &str) -> Option<String> {
    let start = body.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = body[start..].find(&format!("</{tag}>"))? + start;
    Some(body[start..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn example() -> S3 {
        S3 {
            endpoint: "https://s3.amazonaws.com".into(),
            region: "us-east-1".into(),
            bucket: "examplebucket".into(),
            access_key: "AKIAIOSFODNN7EXAMPLE".into(),
            secret_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(),
            path_style: false,
        }
    }

    /// Beispiele aus der AWS-Dokumentation (Signature Version 4).
    #[test]
    fn aws_vectors() {
        let s3 = example();
        let now = Utc.with_ymd_and_hms(2013, 5, 24, 0, 0, 0).unwrap();
        let url = s3.presign("GET", "test.txt", &[], 86400, now).unwrap();
        assert!(url.starts_with("https://examplebucket.s3.amazonaws.com/test.txt?"), "{url}");
        assert!(url.ends_with("X-Amz-Signature=aeeed9bbccd4d02ee5c0109b86d86835f995330da4c265957d157751f604d404"), "{url}");
        // GET Object mit Range (Header-Signatur)
        let empty = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
        let auth = s3.sign_headers(
            "GET",
            "/test.txt",
            "examplebucket.s3.amazonaws.com",
            &[],
            &[("range", "bytes=0-9".into()), ("x-amz-content-sha256", empty.into()), ("x-amz-date", "20130524T000000Z".into())],
            empty,
            now,
        );
        assert!(auth.ends_with("Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"), "{auth}");
        assert_eq!(uri_encode("a b/c", false), "a%20b/c");
        assert_eq!(uri_encode("a b/c", true), "a%20b%2Fc");
    }

    #[test]
    fn path_style_and_validation() {
        let mut s3 = example();
        s3.path_style = true;
        s3.endpoint = "https://fsn1.your-objectstorage.com".into();
        let url = s3.presign("PUT", "backups/x.tar.gz", &[("partNumber", "1".into()), ("uploadId", "abc".into())], 60, Utc::now()).unwrap();
        assert!(url.starts_with("https://fsn1.your-objectstorage.com/examplebucket/backups/x.tar.gz?"), "{url}");
        assert!(url.contains("partNumber=1") && url.contains("uploadId=abc"));
        assert!(s3.validate().is_ok());
        s3.bucket = "Bad_Bucket".into();
        assert!(s3.validate().is_err());
        assert_eq!(xml_tag("<a><UploadId>xyz</UploadId></a>", "UploadId").as_deref(), Some("xyz"));
    }
}
