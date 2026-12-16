use super::render;
use crate::{db::repo::EditionId, error::ErrorCode, pages::PageBytes};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, OnceLock},
};

/// rev 必须来自主库当前快照。
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct PageThumbKey {
    pub id: EditionId,
    pub rev: String,
    pub index: u32,
    pub width: u32,
}
type Output = Result<Arc<[u8]>, ErrorCode>;

#[derive(Default)]
struct State {
    bytes: usize,
    tick: u64,
    entries: HashMap<PageThumbKey, (u64, Arc<[u8]>)>,
    order: BTreeMap<u64, PageThumbKey>,
    flights: HashMap<PageThumbKey, Arc<OnceLock<Output>>>,
}

/// 仅保存编码后的 WebP，生成并发及总时限由协议调度器限制。
pub struct PageThumbCache {
    budget: usize,
    state: Mutex<State>,
}
impl Default for PageThumbCache {
    fn default() -> Self {
        Self::new(64 * 1024 * 1024)
    }
}
impl PageThumbCache {
    /// 设置编码字节预算，单张超预算时只共享当次结果。
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            state: Mutex::default(),
        }
    }

    /// 同键共享读盘、解码和编码，失败不进入 LRU。
    pub fn get(
        &self,
        key: PageThumbKey,
        read: impl FnOnce() -> Result<PageBytes, ErrorCode>,
    ) -> Output {
        let flight = {
            let mut state = self.state.lock().map_err(|_| ErrorCode::Internal)?;
            state.tick += 1;
            let tick = state.tick;
            if let Some((last, bytes)) = state.entries.get_mut(&key) {
                let old = std::mem::replace(last, tick);
                let bytes = bytes.clone();
                state.order.remove(&old);
                state.order.insert(tick, key);
                return Ok(bytes);
            }
            state.flights.entry(key.clone()).or_default().clone()
        };
        let result = flight
            .get_or_init(|| {
                let page = read()?;
                render::page_thumb(&page.bytes, key.width)
                    .map(Arc::from)
                    .map_err(|e| e.code())
            })
            .clone();
        let mut state = self.state.lock().map_err(|_| ErrorCode::Internal)?;
        if state
            .flights
            .get(&key)
            .is_some_and(|f| Arc::ptr_eq(f, &flight))
        {
            state.flights.remove(&key);
            if let Ok(bytes) = &result {
                if bytes.len() <= self.budget {
                    while state.bytes > self.budget - bytes.len() {
                        let (_, victim) = state.order.pop_first().ok_or(ErrorCode::Internal)?;
                        let (_, removed) =
                            state.entries.remove(&victim).ok_or(ErrorCode::Internal)?;
                        state.bytes -= removed.len();
                    }
                    state.tick += 1;
                    let tick = state.tick;
                    state.bytes += bytes.len();
                    state.order.insert(tick, key.clone());
                    state.entries.insert(key, (tick, bytes.clone()));
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pages::ImageMime;
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            Barrier,
        },
        thread,
        time::Duration,
    };

    fn key(index: u32) -> PageThumbKey {
        PageThumbKey {
            id: EditionId(1),
            index,
            width: 128,
            rev: "a".into(),
        }
    }
    fn small() -> Result<PageBytes, ErrorCode> {
        let mut buf = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(16, 20)
            .write_to(&mut buf, image::ImageOutputFormat::Png)
            .unwrap();
        Ok(PageBytes {
            mime: ImageMime::Png,
            bytes: buf.into_inner(),
        })
    }

    #[test]
    fn concurrent_one_read() {
        let cache = PageThumbCache::default();
        let barrier = Barrier::new(8);
        let calls = AtomicUsize::new(0);
        thread::scope(|s| {
            let jobs: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        cache
                            .get(key(0), || {
                                calls.fetch_add(1, Ordering::Relaxed);
                                thread::sleep(Duration::from_millis(50));
                                small()
                            })
                            .unwrap()
                    })
                })
                .collect();
            let results: Vec<_> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
            assert!(results.iter().all(|v| Arc::ptr_eq(v, &results[0])));
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn byte_budget_evicts_least_recent() {
        let data = PageThumbCache::default().get(key(0), small).unwrap();
        assert_eq!(
            image_webp::WebPDecoder::new(std::io::Cursor::new(&data))
                .unwrap()
                .dimensions(),
            (16, 20)
        );
        let cache = PageThumbCache::new(2 * data.len());
        for i in [0, 1, 0, 2] {
            cache.get(key(i), small).unwrap();
            assert!(cache.state.lock().unwrap().bytes <= cache.budget);
        }
        assert!(cache.get(key(0), || Err(ErrorCode::Io)).is_ok());
        assert!(cache.get(key(2), || Err(ErrorCode::Io)).is_ok());
        assert_eq!(cache.get(key(1), || Err(ErrorCode::Io)), Err(ErrorCode::Io));
        let tiny = PageThumbCache::new(data.len() - 1);
        assert_eq!(tiny.get(key(0), small).unwrap(), data);
        assert_eq!(tiny.state.lock().unwrap().bytes, 0);
    }
}
