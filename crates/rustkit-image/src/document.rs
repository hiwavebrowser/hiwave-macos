//! A navigation response is owned by its document, not the HTTP image cache.
//! A fresh, opaque paint key also prevents reuse of the GPU texture from
//! an earlier navigation to the same URL.
use crate::{DecodeNav, ImageError, ImageManager, ImageResult};
use rand::RngCore;
use std::sync::Arc;
use url::Url;

const SCHEME: &str = "rustkit-document-image";

pub fn is_document_key(key: &str) -> bool {
    key.strip_prefix(SCHEME)
        .is_some_and(|rest| rest.starts_with(':'))
}

/// Owns the paint key and any decoded raster until the document leaves.
pub struct DocumentImage {
    manager: Arc<ImageManager>,
    key: Url,
}

impl DocumentImage {
    pub fn new(manager: Arc<ImageManager>, hops: Vec<Url>) -> ImageResult<Self> {
        let mut nonce = [0; 16];
        rand::rngs::OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|err| ImageError::DecodeError(err.to_string()))?;
        let key = Url::parse(&format!("{SCHEME}:{:032x}", u128::from_le_bytes(nonce)))
            .map_err(|err| ImageError::DecodeError(err.to_string()))?;
        manager.record_response_urls(&key, hops);
        Ok(Self { manager, key })
    }

    pub fn key(&self) -> &Url {
        &self.key
    }

    /// Share the normal decode pool and navigation checks, but keep this
    /// response out of the LRU. An active page must survive cache eviction.
    pub async fn decode(
        &mut self,
        mime: Option<&str>,
        bytes: Vec<u8>,
        nav: DecodeNav,
    ) -> ImageResult<()> {
        let pixels = self
            .manager
            .decode_response(&self.key, mime, bytes, nav)
            .await?;
        let mut image = pixels.into_loaded(self.key.clone());
        image.content_type = mime.map(str::to_owned);
        self.manager
            .documents
            .write()
            .map_err(|_| ImageError::DecodeError("document image lock poisoned".into()))?
            .insert(self.key.clone(), Arc::new(image));
        Ok(())
    }
}

impl Drop for DocumentImage {
    fn drop(&mut self) {
        if let Ok(mut documents) = self.manager.documents.write() {
            documents.remove(&self.key);
        }
        if let Ok(mut hops) = self.manager.response_urls.write() {
            hops.remove(&self.key);
        }
    }
}
