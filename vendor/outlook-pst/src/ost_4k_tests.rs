//! Rewrites a sample `.pst` file in [`Layout::Ost4k`] and reads it again. Real `.ost` files hold
//! somebody's mailbox, so there is none to test with.

use std::{
    collections::BTreeMap,
    io::{Cursor, Write},
    rc::Rc,
};

use flate2::{write::ZlibEncoder, Compression};

use crate::{
    crc::compute_crc,
    messaging::{
        attachment::AttachmentData,
        message::Message,
        store::{Store, UnicodeStore},
    },
    ndb::{
        header::{Header, NdbVersion},
        node_id::NodeId,
    },
    PstFile, UnicodePstFile,
};

const SAMPLE: &[u8] = include_bytes!("../examples/submessage.pst");
const NODE_BTREE: usize = 216;
const BLOCK_BTREE: usize = 232;

fn u16_at(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(data[offset..offset + 2].try_into().unwrap())
}

fn u64_at(data: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(data[offset..offset + 8].try_into().unwrap())
}

/// The leaf entries of a BTree in a `.pst` file.
fn leaf_entries(pst: &[u8], page: u64) -> Vec<Vec<u8>> {
    let page = &pst[page as usize..][..512];
    let (count, size, level) = (page[488], page[490], page[491]);
    page.chunks(size.into())
        .take(count.into())
        .flat_map(|entry| match level {
            0 => vec![entry.to_vec()],
            _ => leaf_entries(pst, u64_at(entry, 16)),
        })
        .collect()
}

/// Appends a page and returns its offset.
fn add_page(ost: &mut Vec<u8>, kind: u8, level: u8, entry_size: u8, entries: &[Vec<u8>]) -> u64 {
    ost.resize(ost.len().next_multiple_of(4096), 0);
    let offset = ost.len() as u64;
    let mut page: Vec<u8> = Vec::new();
    for entry in entries {
        page.extend(entry);
        page.resize(page.len().next_multiple_of(entry_size.into()), 0);
    }
    page.resize(4056, 0);
    page.extend((entries.len() as u16).to_le_bytes());
    page.extend((4056 / u16::from(entry_size)).to_le_bytes());
    page.extend([entry_size, level]);
    page.resize(4072, 0);
    let crc = compute_crc(0, &page);
    page.extend([kind, kind, 0, 0]);
    page.extend(crc.to_le_bytes());
    page.extend(offset.to_le_bytes());
    page.resize(4096, 0);
    ost.extend(page);
    offset
}

/// Two levels, to read both kinds of pages.
fn add_btree(ost: &mut Vec<u8>, kind: u8, entry_size: u8, entries: &[Vec<u8>]) -> u64 {
    let pages: Vec<_> = entries
        .chunks(20)
        .map(|entries| {
            let offset = add_page(ost, kind, 0, entry_size, entries).to_le_bytes();
            [&entries[0][..8], &offset, &offset].concat()
        })
        .collect();
    add_page(ost, kind, 1, 24, &pages)
}

/// Returns the entry for the BTree.
fn add_block(ost: &mut Vec<u8>, id: u64, data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    let compressed = encoder.finish().unwrap();
    let stored = if compressed.len() < data.len() {
        &compressed
    } else {
        data
    };
    let size = (stored.len() as u16).to_le_bytes();
    let inflated_size = (data.len() as u16).to_le_bytes();

    ost.resize(ost.len().next_multiple_of(512), 0);
    let offset = ost.len() as u64;
    ost.extend(stored);
    ost.resize((ost.len() + 24).next_multiple_of(512) - 24, 0);
    ost.extend(size);
    ost.extend([0; 2]);
    ost.extend(compute_crc(0, stored).to_le_bytes());
    ost.extend(id.to_le_bytes());
    ost.extend([2, 0]);
    ost.extend(inflated_size);
    ost.extend([0; 4]);

    [
        &id.to_le_bytes()[..],
        &offset.to_le_bytes(),
        &size,
        &inflated_size,
        &[2, 0, 0, 0],
    ]
    .concat()
}

fn to_ost(pst: &[u8]) -> Vec<u8> {
    let mut ost = pst[..564].to_vec();
    let blocks: Vec<_> = leaf_entries(pst, u64_at(pst, BLOCK_BTREE + 8))
        .iter()
        .map(|entry| {
            let start = u64_at(entry, 8) as usize;
            let data = &pst[start..start + usize::from(u16_at(entry, 16))];
            add_block(&mut ost, u64_at(entry, 0), data)
        })
        .collect();
    let block_btree = add_btree(&mut ost, 0x80, 24, &blocks);
    let nodes = leaf_entries(pst, u64_at(pst, NODE_BTREE + 8));
    let node_btree = add_btree(&mut ost, 0x81, 32, &nodes);

    ost[8..14].copy_from_slice(b"SO\x24\0\x0C\0");
    ost[NODE_BTREE + 8..][..8].copy_from_slice(&node_btree.to_le_bytes());
    ost[BLOCK_BTREE + 8..][..8].copy_from_slice(&block_btree.to_le_bytes());
    let crc = compute_crc(0, &ost[8..479]);
    ost[4..8].copy_from_slice(&crc.to_le_bytes());
    let crc = compute_crc(0, &ost[8..524]);
    ost[524..528].copy_from_slice(&crc.to_le_bytes());
    ost
}

fn open(data: Vec<u8>) -> Rc<UnicodeStore> {
    let file = UnicodePstFile::read_from(Box::new(Cursor::new(data))).unwrap();
    UnicodeStore::read(Rc::new(file)).unwrap()
}

fn describe_message(message: &Rc<dyn Message>, out: &mut Vec<String>) {
    out.extend(message.properties().iter().map(|p| format!("{p:?}")));
    if let Some(table) = message.recipient_table() {
        out.push(format!("{} recipients", table.rows_matrix().count()));
    }
    let Some(table) = message.attachment_table() else {
        return;
    };
    for row in table.rows_matrix() {
        let node = NodeId::from(u32::from(row.id()));
        let attachment = message.clone().open_attachment(node).unwrap();
        out.extend(attachment.properties().iter().map(|p| format!("{p:?}")));
        match attachment.data() {
            Some(AttachmentData::Message(inner)) => describe_message(inner, out),
            Some(AttachmentData::Binary(data)) => out.push(format!("{:?}", data.buffer())),
            _ => {}
        }
    }
}

/// Everything in the folder and its subfolders. Counts the messages.
fn describe_folder(store: &UnicodeStore, node: NodeId, out: &mut Vec<String>) -> usize {
    let id = store.properties().make_entry_id(node).unwrap();
    let folder = store.open_folder(&id).unwrap();
    out.extend(folder.properties().iter().map(|p| format!("{p:?}")));
    let mut messages = 0;
    if let Some(table) = folder.contents_table() {
        for row in table.rows_matrix() {
            let node = NodeId::from(u32::from(row.id()));
            let id = store.properties().make_entry_id(node).unwrap();
            describe_message(&store.open_message(&id, None).unwrap(), out);
            messages += 1;
        }
    }
    if let Some(table) = folder.hierarchy_table() {
        for row in table.rows_matrix() {
            let child = u32::from(row.id());
            if child != u32::from(node) {
                messages += describe_folder(store, NodeId::from(child), out);
            }
        }
    }
    messages
}

fn describe(store: &UnicodeStore) -> (usize, Vec<String>) {
    let properties: BTreeMap<_, _> = store.properties().iter().collect();
    let mut out = vec![format!("{properties:?}")];
    let root = store.properties().ipm_sub_tree_entry_id().unwrap();
    let messages = describe_folder(store, root.node_id(), &mut out);
    (messages, out)
}

#[test]
fn reads_the_same_from_an_ost_file() {
    let (messages, pst) = describe(&open(SAMPLE.to_vec()));
    assert!(messages > 0);
    assert_eq!(describe(&open(to_ost(SAMPLE))), (messages, pst));
}

#[test]
fn recognises_the_layout() {
    let file = UnicodePstFile::read_from(Box::new(Cursor::new(to_ost(SAMPLE)))).unwrap();
    assert_eq!(file.header().version(), NdbVersion::Unicode4k);
    assert!(file.header().is_ost());
}

#[test]
fn never_writes_to_an_ost_file() {
    let path = std::env::temp_dir().join(format!("outlook-pst-{}.ost", std::process::id()));
    let data = to_ost(SAMPLE);
    std::fs::write(&path, &data).unwrap();
    let refused = UnicodePstFile::open(&path).unwrap().lock().is_err();
    let after = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(refused);
    assert!(after == data);
}

#[test]
fn rejects_damaged_blocks() {
    let mut ost = to_ost(SAMPLE);
    // The first block follows the header.
    ost[1024 + 4] ^= 0xFF;
    let file = UnicodePstFile::read_from(Box::new(Cursor::new(ost))).unwrap();
    let first = leaf_entries(SAMPLE, u64_at(SAMPLE, BLOCK_BTREE + 8));
    let id = crate::ndb::block_id::UnicodeBlockId::from(u64_at(&first[0], 0));
    assert!(file.read_block(id).is_err());
}
