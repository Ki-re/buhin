#![cfg(test)]
#![cfg(feature = "testkit")]

mod common;

use std::fs;
use std::io::{self, ErrorKind, Read};
use std::sync::Barrier;
use std::thread;

use buhin_core::testkit::{TestHome, assert_store_consistent};
use buhin_core::{BlobStore, ErrorCode, retry_transient};

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn temp_files(home: &TestHome) -> usize {
    fs::read_dir(home.home().tmp()).unwrap().count()
}

fn blob_files(home: &TestHome) -> usize {
    fs::read_dir(home.home().blobs())
        .unwrap()
        .map(|dir| fs::read_dir(dir.unwrap().path()).unwrap().count())
        .sum()
}

#[test]
fn an_access_that_fails_for_good_is_not_repeated() {
    let mut attempts = 0;
    let error = retry_transient(|| -> io::Result<()> {
        attempts += 1;
        Err(ErrorKind::NotFound.into())
    });
    assert_eq!(error.unwrap_err().kind(), ErrorKind::NotFound);
    assert_eq!(attempts, 1);
    assert_eq!(retry_transient(|| Ok(7)).unwrap(), 7);
}

#[test]
fn content_is_stored_once_and_read_back() {
    let home = TestHome::new();
    home.open();
    let blobs = BlobStore::new(home.home());
    assert!(!blobs.exists(ABC).unwrap());
    for _ in 0..2 {
        let stored = blobs.put(b"abc".as_slice(), "path").unwrap();
        assert_eq!(stored, (ABC.to_owned(), 3));
        assert_eq!((blob_files(&home), temp_files(&home)), (1, 0));
    }
    assert!(blobs.exists(ABC).unwrap());
    let mut text = String::new();
    blobs.open(ABC).unwrap().read_to_string(&mut text).unwrap();
    assert_eq!(text, "abc");
    assert_store_consistent(home.home());
}

#[test]
fn a_hash_has_to_be_one_with_content() {
    let home = TestHome::new();
    home.open();
    let blobs = BlobStore::new(home.home());
    for hash in ["", "../../buhin.db", &ABC.to_uppercase()] {
        assert_eq!(
            blobs.open(hash).unwrap_err().code(),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            blobs.exists(hash).unwrap_err().code(),
            ErrorCode::InvalidInput
        );
    }
    let error = blobs.open(ABC).unwrap_err();
    assert_eq!(error.code(), ErrorCode::Store);
    assert_eq!(error.details()["reason"], "corrupt");
    assert_store_consistent(home.home());
}

#[test]
fn many_writers_of_the_same_content_all_succeed() {
    const THREADS: usize = 16;
    let home = TestHome::new();
    home.open();
    for round in 1..=20 {
        let content = vec![u8::try_from(round).unwrap(); 100_000];
        let barrier = Barrier::new(THREADS);
        thread::scope(|scope| {
            for _ in 0..THREADS {
                scope.spawn(|| {
                    let blobs = BlobStore::new(home.home());
                    barrier.wait();
                    let (hash, size) = blobs.put(content.as_slice(), "path").unwrap();
                    assert_eq!(size, 100_000);
                    let mut read = Vec::new();
                    blobs.open(&hash).unwrap().read_to_end(&mut read).unwrap();
                    assert!(read == content);
                });
            }
        });
        assert_eq!((blob_files(&home), temp_files(&home)), (round, 0));
    }
    assert_store_consistent(home.home());
}
