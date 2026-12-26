use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::SeqCst};
use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::GetCurrentProcess;

const JUMP: usize = 5;
const FAR_JUMP: usize = 14;
const ENTRY: usize = 64;
const PAGE: usize = 4096;
const GRAIN: usize = 0x10000;
const REACH: usize = 0x7FF0_0000;

pub struct Patch {
    pub target: usize,
    pub detour: usize,
    pub original: Option<&'static AtomicUsize>,
}

pub struct Instruction {
    pub length: usize,
    pub relative: Option<usize>,
}

pub fn decode(code: &[u8]) -> Option<Instruction> {
    let rex = code.first().copied().filter(|byte| byte & 0xF0 == 0x40);
    let start = rex.is_some() as usize;
    let wide = rex.is_some_and(|rex| rex & 8 != 0);
    let immediate = match *code.get(start)? {
        0x50..=0x57 => return Some(Instruction { length: start + 1, relative: None }),
        0xB8..=0xBF => return Some(Instruction { length: start + if wide { 9 } else { 5 }, relative: None }),
        0x03 | 0x2B | 0x31 | 0x33 | 0x3B | 0x85 | 0x89 | 0x8B | 0x8D => 0,
        0x83 => 1,
        0x81 => 4,
        0xC7 if code.get(start + 1)? & 0x38 == 0 => 4,
        _ => return None,
    };
    let form = *code.get(start + 1)?;
    let (mode, base) = (form >> 6, form & 7);
    let indexed = mode != 3 && base == 4;
    let after = start + 2 + indexed as usize;
    let displacement = match mode {
        0 if base == 5 => 4,
        0 if indexed && code.get(start + 2)? & 7 == 5 => 4,
        1 => 1,
        2 => 4,
        _ => 0,
    };
    Some(Instruction { length: after + displacement + immediate, relative: (mode == 0 && base == 5).then_some(after) })
}

fn distance(from: usize, to: usize) -> Option<[u8; 4]> {
    i32::try_from(to as i64 - from as i64).ok().map(i32::to_le_bytes)
}

fn far_jump(to: usize) -> [u8; FAR_JUMP] {
    let mut code = [0xFF, 0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    code[6..].copy_from_slice(&to.to_le_bytes());
    code
}

pub unsafe fn redirected(target: usize) -> Option<usize> {
    let code = unsafe { std::slice::from_raw_parts(target as *const u8, 8) };
    let offset = |at: usize| i32::from_le_bytes([code[at], code[at + 1], code[at + 2], code[at + 3]]) as isize;
    match code {
        [0xE9, ..] => Some((target + 5).wrapping_add_signed(offset(1))),
        [0xFF, 0x25, ..] => Some(unsafe { ((target + 6).wrapping_add_signed(offset(2)) as *const usize).read_unaligned() }),
        [0x48, 0xFF, 0x25, ..] => Some(unsafe { ((target + 7).wrapping_add_signed(offset(3)) as *const usize).read_unaligned() }),
        _ => None,
    }
}

pub fn relocate(code: &[u8], target: usize, copy: usize) -> Option<Vec<u8>> {
    let mut moved = Vec::new();
    while moved.len() < JUMP {
        let at = moved.len();
        let instruction = decode(&code[at..])?;
        moved.extend_from_slice(code.get(at..at + instruction.length)?);
        if let Some(field) = instruction.relative {
            let field = at + field;
            let old = i32::from_le_bytes(moved[field..field + 4].try_into().ok()?) as i64;
            let new = i32::try_from(old + target as i64 - copy as i64).ok()?;
            moved[field..field + 4].copy_from_slice(&new.to_le_bytes());
        }
    }
    moved.extend_from_slice(&far_jump(target + moved.len()));
    Some(moved)
}

fn page_near(patches: &[Patch]) -> Option<usize> {
    let low = patches.iter().map(|patch| patch.target).max()?.saturating_sub(REACH).max(GRAIN) & !(GRAIN - 1);
    let high = ((patches.iter().map(|patch| patch.target).min()? + REACH).min(0x7FFF_FFFF_0000) & !(GRAIN - 1)) - 1;
    let mut range = MEM_ADDRESS_REQUIREMENTS { LowestStartingAddress: low as *mut c_void, HighestEndingAddress: high as *mut c_void, Alignment: 0 };
    let mut wanted = MEM_EXTENDED_PARAMETER::default();
    wanted.Anonymous1._bitfield = MemExtendedParameterAddressRequirements.0 as u64;
    wanted.Anonymous2.Pointer = &raw mut range as *mut c_void;
    let page = unsafe { VirtualAlloc2(None, None, PAGE, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE.0, Some(&mut [wanted])) };
    (!page.is_null()).then_some(page as usize)
}

unsafe fn redirect(target: usize, relay: usize) -> bool {
    let Some(offset) = distance(target + JUMP, relay) else { return false };
    let mut old = PAGE_PROTECTION_FLAGS(0);
    unsafe {
        if !target.is_multiple_of(8) || VirtualProtect(target as *const c_void, 8, PAGE_EXECUTE_READWRITE, &mut old).is_err() {
            return false;
        }
        let slot = &*(target as *const AtomicU64);
        let mut code = slot.load(SeqCst).to_le_bytes();
        code[0] = 0xE9;
        code[1..JUMP].copy_from_slice(&offset);
        slot.store(u64::from_le_bytes(code), SeqCst);
        let _ = VirtualProtect(target as *const c_void, 8, old, &mut old);
        let _ = FlushInstructionCache(GetCurrentProcess(), Some(target as *const c_void), 8);
    }
    true
}

pub unsafe fn apply(patches: &[Patch]) -> bool {
    if patches.len() * ENTRY > PAGE || patches.iter().any(|patch| !patch.target.is_multiple_of(8)) {
        return false;
    }
    let Some(page) = page_near(patches) else { return false };
    for (index, patch) in patches.iter().enumerate() {
        let relay = page + index * ENTRY;
        let copy = relay + 16;
        unsafe { std::ptr::copy_nonoverlapping(far_jump(patch.detour).as_ptr(), relay as *mut u8, FAR_JUMP) };
        let Some(original) = patch.original else { continue };
        if let Some(next) = unsafe { redirected(patch.target) } {
            original.store(next, SeqCst);
            continue;
        }
        let code = unsafe { std::slice::from_raw_parts(patch.target as *const u8, 32) };
        let Some(moved) = relocate(code, patch.target, copy).filter(|moved| moved.len() <= ENTRY - 16) else { return false };
        unsafe { std::ptr::copy_nonoverlapping(moved.as_ptr(), copy as *mut u8, moved.len()) };
        original.store(copy, SeqCst);
    }
    let mut old = PAGE_PROTECTION_FLAGS(0);
    unsafe {
        if VirtualProtect(page as *const c_void, PAGE, PAGE_EXECUTE_READ, &mut old).is_err() || FlushInstructionCache(GetCurrentProcess(), Some(page as *const c_void), PAGE).is_err() {
            return false;
        }
        patches.iter().enumerate().all(|(index, patch)| redirect(patch.target, page + index * ENTRY))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_code_still_reaches_the_same_address() {
        let code = [0x48, 0x83, 0xEC, 0x28, 0x83, 0x3D, 0x89, 0xA6, 0x09, 0x00, 0x05, 0x74, 0x10, 0x48, 0x83, 0xC4];
        let (target, copy) = (0x7FFC_CE36_0000, 0x7FFC_CD00_0010);
        let moved = relocate(&code, target, copy).unwrap();
        let field = i32::from_le_bytes(moved[6..10].try_into().unwrap()) as i64;
        assert_eq!(copy as i64 + field, target as i64 + 0x9A689);
        assert_eq!(moved[11..17], [0xFF, 0x25, 0, 0, 0, 0]);
        assert_eq!(moved[17..25], (target + 11).to_le_bytes());
    }

    #[test]
    fn code_it_does_not_know_is_refused() {
        for code in [[0xE8, 0, 0, 0, 0, 0x90, 0x90, 0x90], [0x74, 0x10, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90], [0x0F, 0x57, 0xC0, 0x90, 0x90, 0x90, 0x90, 0x90]] {
            assert!(relocate(&code, 0x1000_0000, 0x1100_0000).is_none());
        }
    }
}
