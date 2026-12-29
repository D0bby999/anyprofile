// SPDX-License-Identifier: AGPL-3.0-or-later
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::cmp::Ordering;

pub const PROP_AREA_MAGIC: u32 = 0x504f_5250;
pub const PROP_AREA_VERSION: u32 = 0xfc6e_d0ab;
pub const PROP_AREA_HDR_SIZE: usize = 128;
pub const PROP_VALUE_MAX: usize = 92;
pub const PROP_INFO_NAME_OFF: usize = 4 + PROP_VALUE_MAX;
pub const SERIAL_DIRTY_BIT: u32 = 1 << 0;
pub const SERIAL_LEN_SHIFT: u32 = 24;
pub const SERIAL_VALUE_MASK: u32 = 0x00ff_ffff;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropErr {
    BadArea,
    NotFound,
    TooLong,
}

fn read_u32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(buf[off..off + 4].try_into().unwrap())
}

fn write_u32(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

pub fn valid_prop_area(buf: &[u8]) -> Result<u32, PropErr> {
    if buf.len() < PROP_AREA_HDR_SIZE {
        return Err(PropErr::BadArea);
    }
    let magic = read_u32(buf, 8);
    let ver = read_u32(buf, 12);
    if magic != PROP_AREA_MAGIC || ver != PROP_AREA_VERSION {
        return Err(PropErr::BadArea);
    }
    let mut used = read_u32(buf, 0) as usize;
    let max_used = buf.len() - PROP_AREA_HDR_SIZE;
    if used > max_used {
        used = max_used;
    }
    Ok(used as u32)
}

// Match Bionic's length-first BST ordering in prop_bt.
fn cmp_prop_name(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

pub fn find_prop_info_offset(buf: &[u8], name: &str) -> Result<usize, PropErr> {
    let used = valid_prop_area(buf)? as usize;
    let data = &buf[PROP_AREA_HDR_SIZE..PROP_AREA_HDR_SIZE + used];
    if data.len() < 20 {
        return Err(PropErr::NotFound);
    }
    let mut node_off = 0usize;
    for seg in name.split('.') {
        if node_off + 20 > data.len() {
            return Err(PropErr::NotFound);
        }
        let mut cur = read_u32(data, node_off + 16) as usize;
        let mut found = None;
        for _ in 0..4096 {
            if cur == 0 || cur + 20 > data.len() {
                break;
            }
            let nlen = read_u32(data, cur) as usize;
            if cur + 20 + nlen > data.len() {
                return Err(PropErr::NotFound);
            }
            let Ok(cur_name) = std::str::from_utf8(&data[cur + 20..cur + 20 + nlen]) else {
                return Err(PropErr::NotFound);
            };
            match cmp_prop_name(seg, cur_name) {
                Ordering::Equal => {
                    found = Some(cur);
                    break;
                }
                Ordering::Less => cur = read_u32(data, cur + 8) as usize,
                Ordering::Greater => cur = read_u32(data, cur + 12) as usize,
            }
        }
        let Some(next) = found else {
            return Err(PropErr::NotFound);
        };
        node_off = next;
    }
    if node_off + 8 > data.len() {
        return Err(PropErr::NotFound);
    }
    let prop_off = read_u32(data, node_off + 4) as usize;
    if prop_off == 0 || prop_off + PROP_INFO_NAME_OFF + name.len() + 1 > data.len() {
        return Err(PropErr::NotFound);
    }
    let abs_off = PROP_AREA_HDR_SIZE + prop_off;
    let got_name = &buf[abs_off + PROP_INFO_NAME_OFF..abs_off + PROP_INFO_NAME_OFF + name.len() + 1];
    if &got_name[..name.len()] != name.as_bytes() || got_name[name.len()] != 0 {
        return Err(PropErr::NotFound);
    }
    Ok(abs_off)
}

pub fn read_prop_in_area(buf: &[u8], name: &str) -> Option<String> {
    let off = find_prop_info_offset(buf, name).ok()?;
    let serial = read_u32(buf, off);
    let vlen = (serial >> SERIAL_LEN_SHIFT) as usize;
    if vlen >= PROP_VALUE_MAX {
        return None;
    }
    String::from_utf8(buf[off + 4..off + 4 + vlen].to_vec()).ok()
}

pub fn patch_prop_in_area(buf: &mut [u8], name: &str, value: &str) -> Result<bool, PropErr> {
    if value.len() >= PROP_VALUE_MAX {
        return Err(PropErr::TooLong);
    }
    let off = find_prop_info_offset(buf, name)?;
    let serial = read_u32(buf, off);
    let old_len = (serial >> SERIAL_LEN_SHIFT) as usize;
    if old_len >= PROP_VALUE_MAX {
        return Err(PropErr::TooLong);
    }
    if &buf[off + 4..off + 4 + old_len] == value.as_bytes() {
        return Ok(false);
    }
    if value.len() > old_len {
        return Err(PropErr::TooLong);
    }
    // Mark dirty (odd serial), write NUL-padded value, then publish new length + even counter.
    let dirty = (serial & SERIAL_VALUE_MASK) | SERIAL_DIRTY_BIT;
    write_u32(buf, off, dirty);
    buf[off + 4..off + 4 + PROP_VALUE_MAX].fill(0);
    buf[off + 4..off + 4 + value.len()].copy_from_slice(value.as_bytes());
    let next_cnt = ((serial & SERIAL_VALUE_MASK).wrapping_add(2)) & !SERIAL_DIRTY_BIT & SERIAL_VALUE_MASK;
    write_u32(buf, off, ((value.len() as u32) << SERIAL_LEN_SHIFT) | next_cnt);
    let area_serial = read_u32(buf, 4);
    write_u32(buf, 4, area_serial.wrapping_add(1));
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_single_prop_area(name: &str, value: &str) -> Vec<u8> {
        let mut buf = vec![0u8; 4096];
        write_u32(&mut buf, 8, PROP_AREA_MAGIC);
        write_u32(&mut buf, 12, PROP_AREA_VERSION);

        let mut cursor = 20usize; // root prop_bt at data[0..20]
        let mut parent = 0usize;
        let parts: Vec<&str> = name.split('.').collect();
        for seg in &parts {
            let node = cursor;
            write_u32(&mut buf, PROP_AREA_HDR_SIZE + parent + 16, node as u32);
            write_u32(&mut buf, PROP_AREA_HDR_SIZE + node, seg.len() as u32);
            buf[PROP_AREA_HDR_SIZE + node + 20..PROP_AREA_HDR_SIZE + node + 20 + seg.len()]
                .copy_from_slice(seg.as_bytes());
            cursor = (node + 20 + seg.len() + 1 + 3) & !3;
            parent = node;
        }
        let prop_off = cursor;
        write_u32(&mut buf, PROP_AREA_HDR_SIZE + parent + 4, prop_off as u32);
        let serial = ((value.len() as u32) << SERIAL_LEN_SHIFT) | 2;
        write_u32(&mut buf, PROP_AREA_HDR_SIZE + prop_off, serial);
        buf[PROP_AREA_HDR_SIZE + prop_off + 4..PROP_AREA_HDR_SIZE + prop_off + 4 + value.len()]
            .copy_from_slice(value.as_bytes());
        buf[PROP_AREA_HDR_SIZE + prop_off + PROP_INFO_NAME_OFF
            ..PROP_AREA_HDR_SIZE + prop_off + PROP_INFO_NAME_OFF + name.len()]
            .copy_from_slice(name.as_bytes());
        let used = prop_off + PROP_INFO_NAME_OFF + name.len() + 1;
        write_u32(&mut buf, 0, used as u32);
        buf
    }

    #[test]
    fn reads_and_patches_bionic_prop_area() {
        let mut area = build_single_prop_area("ro.boot.verifiedbootstate", "orange");
        assert_eq!(
            read_prop_in_area(&area, "ro.boot.verifiedbootstate").as_deref(),
            Some("orange")
        );
        assert!(patch_prop_in_area(&mut area, "ro.boot.verifiedbootstate", "green").unwrap());
        assert_eq!(
            read_prop_in_area(&area, "ro.boot.verifiedbootstate").as_deref(),
            Some("green")
        );
        // Second patch with same value is a no-op.
        assert!(!patch_prop_in_area(&mut area, "ro.boot.verifiedbootstate", "green").unwrap());
    }
}
