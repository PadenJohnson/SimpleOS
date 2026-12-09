//! ZIP archives (`doc::zip`, what Files unpacks and makes): an archive made and unpacked
//! again by its directory, as Files does, and the things an archive from elsewhere can try.

use crate::doc::zip;
use crate::drive::Tally;

/// Every member's (name, folder?, contents or why not), read by the directory.
fn unpack_all(b: &[u8]) -> Result<Vec<(String, bool, Result<Vec<u8>, &'static str>)>, &'static str> {
    let tail = &b[b.len().saturating_sub(zip::TAIL as usize)..];
    let d = zip::find_directory(tail, b.len() as u64)?;
    let dir = &b[d.at as usize..(d.at + d.len) as usize];
    Ok(zip::members(dir, d.count)?
        .into_iter()
        .map(|m| {
            let data = zip::data_start(&m, &b[m.local as usize..]).and_then(|at| zip::unpack(&m, &b[at as usize..(at + m.packed) as usize], true));
            (m.name.clone(), m.is_dir, data)
        })
        .collect())
}

fn find(b: &[u8], what: &[u8]) -> usize {
    b.windows(what.len()).position(|w| w == what).expect("bytes to patch")
}

pub fn run(t: &mut Tally) {
    t.area("ZIP archives");
    let text = "The quick brown fox jumps over the lazy dog. ".repeat(500).into_bytes();
    let mut noise = vec![0u8; 20_000];
    let mut seed = 0x1234_5678u32;
    for b in noise.iter_mut() {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        *b = seed as u8;
    }
    let mut w = zip::Writer::new((46 << 25) | (12 << 21) | (9 << 16));
    w.add("Trip/notes.txt", &text);
    w.add("Trip/day 1/photo.jpg", &noise);
    w.add("Trip/Größe.csv", b"a,b\n");
    w.add("Trip/nothing", b"");
    w.add_folder("Trip/empty");
    let made = w.finish();
    let all = unpack_all(&made);
    t.yes("made: its directory is found at its end", all.is_ok());
    let all = all.unwrap_or_default();
    t.check("made: five members", &all.len().to_string(), "5");
    let d = zip::find_directory(&made[made.len().saturating_sub(zip::TAIL as usize)..], made.len() as u64).unwrap();
    let ms = zip::members(&made[d.at as usize..(d.at + d.len) as usize], d.count).unwrap();
    t.yes("made: words are packed (22,500 bytes into under 200)", ms[0].method == 8 && ms[0].packed < 200);
    t.yes("made: a photo goes in as it is", ms[1].method == 0 && ms[1].packed == 20_000);
    let same = |i: usize, want: &[u8]| all.get(i).is_some_and(|(_, _, d)| d.as_deref() == Ok(want));
    t.yes("made: every member comes out as it went in, check sums right", same(0, &text) && same(1, &noise) && same(2, b"a,b\n") && same(3, b""));
    t.yes("made: the empty folder is a folder", all.get(4).is_some_and(|(n, dir, _)| *dir && n == "Trip/empty/"));
    let whole = zip::read(&made).unwrap_or_default();
    t.yes("made: read whole, the four files are there with their names", whole.len() == 4 && whole[2].0 == "Trip/Größe.csv" && whole[0].1 == text);

    // A name in the old DOS character set (no UTF-8 flag): "caf\x82.txt" is café.txt.
    let mut w = zip::Writer::new(0);
    w.add("cafX.txt", b"coffee");
    let mut old = w.finish();
    for _ in 0..2 {
        let i = find(&old, b"cafX.txt");
        old[i + 3] = 0x82;
    }
    for sig in [&[0x50u8, 0x4B, 0x03, 0x04][..], &[0x50, 0x4B, 0x01, 0x02]] {
        let i = find(&old, sig) + if sig[2] == 3 { 6 } else { 8 };
        old[i + 1] &= !0x08; // names not said to be UTF-8
    }
    t.check("a name in the old DOS character set", &unpack_all(&old).map(|v| v[0].0.clone()).unwrap_or_default(), "café.txt");

    // A member locked with a password (its flag set), a damaged one, and not a ZIP at all.
    let mut locked = made.clone();
    let (l, c) = (find(&locked, &[0x50, 0x4B, 0x03, 0x04]), find(&locked, &[0x50, 0x4B, 0x01, 0x02]));
    locked[l + 6] |= 1;
    locked[c + 8] |= 1;
    t.check("a member locked with a password is refused", unpack_all(&locked).ok().and_then(|v| v[0].2.clone().err()).unwrap_or("unpacked"), "The file is password protected");
    let mut bad = made.clone();
    let i = find(&bad, &noise[..64]);
    bad[i + 100] ^= 1;
    t.check("a member that isn't what its check sum says is refused", unpack_all(&bad).ok().and_then(|v| v[1].2.clone().err()).unwrap_or("unpacked"), "Damaged zip data");
    t.check("something that isn't a ZIP", unpack_all(&noise).err().unwrap_or("read"), "Not a zip file");

    // Names that would leave the folder an archive is unpacked into, or can't be file names.
    t.yes("a name that climbs out (../evil.txt) is refused", zip::safe_path("../evil.txt").is_none());
    t.yes("so is one that climbs out later (a/../../b.txt)", zip::safe_path("a/../../b.txt").is_none());
    t.check("a path from the root stays inside", &zip::safe_path("/abs.txt").unwrap_or_default(), "abs.txt");
    t.check("a drive letter becomes a folder", &zip::safe_path("C:\\win\\x.txt").unwrap_or_default(), "C_/win/x.txt");
    t.check("signs a file name can't have are replaced", &zip::safe_path("que?st*ion.txt").unwrap_or_default(), "que_st_ion.txt");
}
