//! A bounded LRU image cache, after gpui's examples/image_gallery.rs (Apache-2.0).
//!
//! Wrap the part of the tree that shows posters: `image_cache(lru_image_cache("posters", 30))
//! .child(...)`. Images beyond the capacity are dropped (and their GPU textures released), so
//! memory stays bounded however large the library is. The cache lives while its element is
//! rendered: a cache around the show page releases the banner when the page closes.

use std::{collections::HashMap, sync::Arc};

use futures::FutureExt;
use gpui::{
    App, AppContext, Asset as _, AssetLogger, Context, ElementId, Entity, ImageAssetLoader, ImageCache,
    ImageCacheItem, ImageCacheProvider, Window, hash,
};

pub fn lru_image_cache(id: impl Into<ElementId>, max_items: usize) -> LruImageCacheProvider {
    LruImageCacheProvider { id: id.into(), max_items }
}

pub struct LruImageCacheProvider {
    id: ElementId,
    max_items: usize,
}

impl ImageCacheProvider for LruImageCacheProvider {
    fn provide(&mut self, window: &mut Window, cx: &mut App) -> gpui::AnyImageCache {
        window
            .with_global_id(self.id.clone(), |global_id, window| {
                window.with_element_state::<Entity<LruImageCache>, _>(
                    global_id,
                    |state, _window| {
                        let cache = state
                            .unwrap_or_else(|| cx.new(|cx| LruImageCache::new(self.max_items, cx)));
                        // A resized window changes the capacity in place; the next `load`
                        // evicts down to it.
                        if cache.read(cx).max_items != self.max_items {
                            cache.update(cx, |c, _| c.max_items = self.max_items);
                        }
                        (cache.clone(), cache)
                    },
                )
            })
            .into()
    }
}

pub struct LruImageCache {
    max_items: usize,
    /// Most recently used first.
    usages: Vec<u64>,
    cache: HashMap<u64, ImageCacheItem>,
}

impl LruImageCache {
    fn new(max_items: usize, cx: &mut Context<Self>) -> Self {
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
