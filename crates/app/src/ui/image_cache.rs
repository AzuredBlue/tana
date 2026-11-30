//! A bounded LRU image cache, after gpui's examples/image_gallery.rs (Apache-2.0).
//!
//! Own the cache as an `Entity<LruImageCache>` and give every image `.image_cache(&cache)`.
//! Do not use gpui's `image_cache(provider)` wrapper element: it does not push the cache while
//! list rows are laid out, so those `img`s fall back to gpui's global asset cache, which decodes
//! every poster a second time and never frees it (measured: twice the RGBA memory).
//!
//! Images beyond the capacity are dropped (and their GPU textures released), so memory stays
//! bounded however large the library is. Dropping the entity releases everything it holds.

use std::{collections::HashMap, sync::Arc};

use futures::FutureExt;
use gpui::{
    App, Asset as _, AssetLogger, Context, ImageAssetLoader, ImageCache, ImageCacheItem,
    Window, hash,
};

pub struct LruImageCache {
    max_items: usize,
    /// Most recently used first.
    usages: Vec<u64>,
    cache: HashMap<u64, ImageCacheItem>,
}

impl LruImageCache {
    pub fn new(max_items: usize, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            for (_, mut item) in std::mem::take(&mut this.cache) {
                if let Some(Ok(image)) = item.get() {
                    cx.drop_image(image, None);
                }
            }
        })
        .detach();
        Self {
            max_items,
            usages: Vec::with_capacity(max_items),
            cache: HashMap::with_capacity(max_items),
        }
    }

    /// A resized window changes the capacity in place; the next `load` evicts down to it.
    pub fn set_capacity(&mut self, max_items: usize) {
        self.max_items = max_items;
    }
}

impl ImageCache for LruImageCache {
    fn load(
        &mut self,
        resource: &gpui::Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<gpui::RenderImage>, gpui::ImageCacheError>> {
        let key = hash(resource);

        if let Some(item) = self.cache.get_mut(&key) {
            if let Some(ix) = self.usages.iter().position(|k| *k == key) {
                self.usages.remove(ix);
                self.usages.insert(0, key);
            }
            return item.get();
        }

        let fut = AssetLogger::<ImageAssetLoader>::load(resource.clone(), cx);
        let task = cx.background_executor().spawn(fut).shared();
        while self.usages.len() >= self.max_items.max(1) {
            let Some(oldest) = self.usages.pop() else { break };
            if let Some(mut item) = self.cache.remove(&oldest)
                && let Some(Ok(image)) = item.get()
            {
                cx.drop_image(image, Some(window));
            }
        }
        self.cache.insert(key, ImageCacheItem::Loading(task.clone()));
        self.usages.insert(0, key);

        let view = window.current_view();
        window
            .spawn(cx, async move |cx| {
                _ = task.await;
                cx.on_next_frame(move |_, cx| cx.notify(view));
            })
            .detach();

        None
    }
}
