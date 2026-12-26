use ironmem_blob::*;
use std::{fs, io::ErrorKind, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("im-{}-{}", std::process::id(), label));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn store(&self) -> FileStore {
        FileStore::open(&self.0).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn roundtrip(store: &dyn BlobStore) {
    let api = Blobs::new(store, 8192).unwrap();
    assert_eq!(api.get(&[1; 32]).unwrap_err().kind(), ErrorKind::NotFound);
    for data in [&b""[..], &b"hello"[..], &[255, 0, 191, 54], &vec![47; 8192]] {
        let id = api.put(data).unwrap();
        assert_eq!(api.put(data).unwrap(), id);
        assert_eq!(api.get(&id).unwrap(), data);
    }
    assert!(api.put(&[0; 8193]).is_err());
}
#[test]
fn memory_roundtrip() {
    roundtrip(&MemoryStore::new(8, 100000))
}
#[test]
fn disk_roundtrip() {
    roundtrip(&Temp::new("roundtrip").store())
}
#[test]
fn old_frame() {
    let raw = include_bytes!("../../../tests/fixtures/ccr/zstd-0.13.3/source.txt");
    let store = MemoryStore::new(1, 4096);
    store
        .put_if_absent(
            &key(raw),
            include_bytes!("../../../tests/fixtures/ccr/zstd-0.13.3/plain.zst"),
        )
        .unwrap();
    let api = Blobs::new(&store, 8192).unwrap();
    assert_eq!(api.get(&key(raw)).unwrap(), raw);
    assert_eq!(api.put(raw).unwrap(), key(raw));
}
#[test]
fn capacity() {
    let store = MemoryStore::new(1, 4096);
    let api = Blobs::new(&store, 256).unwrap();
    let k = api.put(b"first").unwrap();
    assert!(api.put(b"second").is_err());
    assert_eq!(api.put(b"first").unwrap(), k);
    assert!(MemoryStore::new(5, 3).put_if_absent(&k, b"four").is_err());
}
#[test]
fn persists() {
    let dir = Temp::new("persist");
    let id = Blobs::new(&dir.store(), 100)
        .unwrap()
        .put(b"reopen")
        .unwrap();
    assert_eq!(
        Blobs::new(&dir.store(), 100).unwrap().get(&id).unwrap(),
        b"reopen"
    );
}
#[test]
fn rejects_wrong_content_even_on_duplicate() {
    let store = MemoryStore::new(1, 1024);
    let id = key(b"expected");
    store
        .put_if_absent(&id, &zstd::encode_all(&b"replaced"[..], 1).unwrap())
        .unwrap();
    let api = Blobs::new(&store, 4096).unwrap();
    assert!(api.get(&id).is_err());
    assert!(api.put(b"expected").is_err());
}
#[test]
fn rejects_malformed_frames() {
    let store = MemoryStore::new(1, 1024);
    let id = key(b"raw");
    store.put_if_absent(&id, b"raw").unwrap();
    assert!(Blobs::new(&store, 256).unwrap().get(&id).is_err());
}
#[test]
fn bounds() {
    let store = MemoryStore::new(4, 100000);
    assert!(Blobs::new(&store, 0).is_err());
    assert!(Blobs::new(&store, usize::MAX).is_err());
    let id = Blobs::new(&store, 4096).unwrap().put(&[1; 4096]).unwrap();
    assert!(Blobs::new(&store, 64).unwrap().get(&id).is_err());
    assert!(store.fetch(&id, 1).is_err());
}
#[test]
fn concurrent_publication() {
    let dir = Temp::new("concurrent");
    let store = dir.store();
    std::thread::scope(|s| {
        for _ in 0..6 {
            s.spawn(|| {
                let api = Blobs::new(&store, 256).unwrap();
                let id = api.put(b"shared value").unwrap();
                assert_eq!(api.get(&id).unwrap(), b"shared value");
            });
        }
    });
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
}
#[test]
fn cross_backend() {
    let disk = Temp::new("transfer");
    let ram = MemoryStore::new(4, 2000);
    let id = Blobs::new(&ram, 2048).unwrap().put(b"portable").unwrap();
    disk.store()
        .put_if_absent(&id, &ram.fetch(&id, 2000).unwrap())
        .unwrap();
    assert_eq!(
        Blobs::new(&disk.store(), 2048).unwrap().get(&id).unwrap(),
        b"portable"
    );
}
