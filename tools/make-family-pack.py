#!/usr/bin/env python3
"""The Theos Family Pack: a separate download of public-domain things for families, to put on
a USB stick (or copy into Theos storage): cartoons and short films, songs and music, photos,
and children's books with their pictures. Everything in it is in the public domain in the US
(or given to it: CC0), and each folder has a CREDITS.txt saying where each thing came from.

  tools/make-family-pack.py [--no-zip]

Downloads (once; kept in ~/.cache/theos-family/pack) from Wikimedia Commons (films, music
and photos; each file's licence is checked against Commons' own record before it's kept),
the Internet Archive (LibriVox's sung carols) and Project Gutenberg's mirror (books, left
exactly as published, with the Project Gutenberg License inside each). Then writes
dist/theos-family-pack.zip, whose top level is the folders Photos, Videos, Music and Books,
as Theos's apps look for them. tools/publish-family-pack.sh puts it on GitHub, in a release
of its own (not every push: it doesn't change with the code).

Python 3 and nothing else; requests a few seconds apart (Commons asks for that).
"""
import json, os, re, sys, time, html, zipfile, urllib.parse, urllib.request

UA = "family-pack-builder/1.0 (one-off downloads)"
CACHE = os.path.expanduser("~/.cache/theos-family/pack")
# Films as downloaded, before they're made smaller for the pack.
SOURCES = os.path.expanduser("~/.cache/theos-family/sources")
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
API = "https://commons.wikimedia.org/w/api.php"

# ---- what's in it ------------------------------------------------------------------------

# Cartoons and short films (Commons file, name here). The 1927-30 cartoons became public
# domain on New Year's Day 95 years on. Left out on purpose: cartoons of the time with racist
# caricatures (Little Nemo's "Impie", the wartime Superman shorts) or smoking and drinking
# gags (The Gallopin' Gaucho).
VIDEOS = [
    ("File:Steamboat Willie (1928) by Walt Disney.webm", "Steamboat Willie (1928)"),
    ("File:Plane Crazy (1929) with sound.webm", "Plane Crazy (1929)"),
    ("File:004 - The Barn Dance.webm", "The Barn Dance (1929)"),
    ("File:005 - The Opry House.webm", "The Opry House (1929)"),
    ("File:The Karnival Kid (1929).webm", "The Karnival Kid (1929)"),
    ("File:The Haunted House (1929).webm", "The Haunted House (1929)"),
    ("File:The Chain Gang.webm", "The Chain Gang (1930)"),
    ("File:The Skeleton Dance (1929).webm", "The Skeleton Dance (1929)"),
    ("File:Springtime (1929).webm", "Springtime (1929)"),
    ("File:Silly Symphonies - Summer (1930).webm", "Summer (1930)"),
    ("File:Autumn (1930).webm", "Autumn (1930)"),
    ("File:Winter (1930) (SD).webm", "Winter (1930)"),
    ("File:Midnight in a Toy Shop (1930).webm", "Midnight in a Toy Shop (1930)"),
    ("File:Trolley Troubles (1927).webm", "Oswald the Lucky Rabbit - Trolley Troubles (1927)"),
    ("File:Alice's Wonderland (1923).webm", "Alice's Wonderland (1923)"),
    ("File:Felix the Cat in Astronomeous (1928).webm", "Felix the Cat - Astronomeous (1928)"),
    ("File:Switches Witches (1927).webm", "Felix the Cat - Switches Witches (1927)"),
    ("File:Winsor McCay (1914)Gertie the Dinosaur.webm", "Gertie the Dinosaur (1914)"),
    ("File:The Mechanical Monsters.webm", "Superman - The Mechanical Monsters (1941)"),
    ("File:Billion Dollar Limited.webm", "Superman - Billion Dollar Limited (1942)"),
    ("File:The Arctic Giant.webm", "Superman - The Arctic Giant (1942)"),
    ("File:Popeye The Sailor Meets Sindbad The Sailor (1936).webm", "Popeye the Sailor Meets Sindbad the Sailor (1936)"),
    ("File:Le Voyage dans la Lune (1902, color).webm", "A Trip to the Moon (1902)"),
    ("File:One Week (1920).webm", "Buster Keaton - One Week (1920)"),
    ("File:The Rink (1916).webm", "Charlie Chaplin - The Rink (1916)"),
]

# Songs and music: (Commons file or ("ia", item, file, credit), name here, artist).
SONGS = [
    ("File:Twinkle Twinkle Little Star - sung with full lyrics.ogg", "Twinkle, Twinkle, Little Star", "Derrick Coetzee"),
    ("File:Happy Birthday to You.ogg", "Happy Birthday to You", "Traditional"),
    ("File:Old MacDonald Had a Farm (pg).mid", "Old MacDonald Had a Farm", "Traditional"),
    ("File:Frère Jacques (minor - major).mid", "Frère Jacques", "Traditional"),
    ("File:London Bridge Is Falling Down (pg).mid", "London Bridge Is Falling Down", "Traditional"),
    ("File:Pop! goes the Weasel.mid", "Pop Goes the Weasel", "Traditional"),
    ("File:Mary Had a Little Lamb.ogg", "Mary Had a Little Lamb", "Traditional"),
    ('File:Two-Step, "Teddy Bears Picnic" American Symphony Orchestra, Edison wax Amberol cylinder record 255.opus', "The Teddy Bears' Picnic", "American Symphony Orchestra (Edison, 1908)"),
    ("File:Brahms - Schumann-Heink - Wiegenlied (Berceuse) (1915).ogg", "Brahms's Lullaby", "Ernestine Schumann-Heink (1915)"),
    ("File:Jingle Bells full Ab.mid", "Jingle Bells (tune)", "Traditional"),
    (("ia", "carol_collection_0912", "cc09_28_jinglebells_rd_64kb.mp3", "LibriVox volunteers"), "Jingle Bells (The One-Horse Open Sleigh)", "LibriVox volunteers"),
    (("ia", "carol_collection_0912", "cc09_16_deckthehalls_kara_64kb.mp3", "LibriVox volunteers"), "Deck the Halls", "LibriVox volunteers"),
    (("ia", "carol_collection_0912", "cc09_25_awayinamanger_kb_64kb.mp3", "LibriVox volunteers"), "Away in a Manger", "LibriVox volunteers"),
    ("File:Offenbach - Orpheus in the Underworld - Overture, Can Can section.ogg", "Offenbach - Can-Can", "Musopen"),
    ("File:The Modena Chamber Orchestra - Vivaldi's Spring, RV 269 - I. Allegro.ogg", "Vivaldi - Spring", "The Modena Chamber Orchestra"),
    ("File:Mozart K525 Serenade in G Major 1 - Allegro.ogg", "Mozart - Eine kleine Nachtmusik", "Musopen"),
    ("File:Minuet in G major, Anh. 114 - Notebook for Anna Magdalena Bach.ogg", "Bach - Minuet in G", "Musopen"),
    ("File:Bach, Johann Sebastian - Suite No.2 in B Minor - X. Badinerie.ogg", "Bach - Badinerie", "Musopen"),
    ("File:Grieg - Peer Gynt Suite No. 1, Op. 46 - III. Anitra's Dance (Musopen Symphony).flac", "Grieg - Anitra's Dance", "Musopen Symphony"),
    ("File:Bizet - Carmen - Toreador Song (French, Musopen).ogg", "Bizet - Toreador Song", "Musopen"),
    ("File:Tchaikovsky - Swan Lake Op.20 - Act II Pt.1.ogg", "Tchaikovsky - Swan Lake", "Musopen"),
    ("File:A Midsummer Night's Dream Op. 61 Dance of Clowns (Mendelssohn) European Archive.ogg", "Mendelssohn - Dance of the Clowns", "European Archive"),
    ("File:Ludwig van Beethoven - sonata no. 14 in c sharp minor 'moonlight', op. 27 no. 2 - i. adagio sostenuto.ogg", "Beethoven - Moonlight Sonata", "Musopen"),
    ("File:1906 - Scott Joplin's Maple Leaf Rag (1899) played by the United States Marine Band.ogg", "Joplin - Maple Leaf Rag", "United States Marine Band (1906)"),
    ("File:Washington Post.ogg", "Sousa - The Washington Post", "United States Marine Band"),
    ("File:The Thunderer.ogg", "Sousa - The Thunderer", "United States Marine Band"),
    ("File:The Circus Bee.ogg", "Fillmore - The Circus Bee", "United States Marine Band"),
    ("File:USMC Band - Radetzky March.mp3", "Strauss - Radetzky March", "United States Marine Band"),
    ("File:You're a Grand Old Flag, MCB Camp Pendleton, February 2012.oga", "You're a Grand Old Flag", "Marine Corps Band, Camp Pendleton"),
]

# Photos (Commons file, name here), shown at up to 2560 pixels across.
PHOTOS = [l.split("|") for l in open(os.path.join(ROOT, "tools", "family-pack-photos.txt"), encoding="utf-8").read().splitlines() if l and not l.startswith("#")] if os.path.exists(os.path.join(ROOT, "tools", "family-pack-photos.txt")) else []

# Children's books with their pictures (Project Gutenberg number, name here).
BOOKS = [
    (14407, "The Tale of Benjamin Bunny"), (14872, "The Tale of Squirrel Nutkin"),
    (15137, "The Tale of Mrs. Tiggy-Winkle"), (14220, "The Tale of the Flopsy Bunnies"),
    (15077, "The Tale of Mr. Jeremy Fisher"), (45264, "The Tale of Two Bad Mice"),
    (15284, "The Tale of Johnny Town-Mouse"), (17089, "The Tale of Mrs. Tittlemouse"),
    (14797, "The Tale of Timmy Tiptoes"), (10557, "Johnny Crow's Party"),
    (15661, "The Golden Goose Book"), (18735, "The Little Red Hen"),
    (25877, "The Little Gingerbread Man"), (12109, "The House That Jack Built"),
    (19177, "Hey Diddle Diddle and Baby Bunting"), (22888, "Under the Window"),
    (19994, "The Aesop for Children"), (18190, "Raggedy Ann Stories"),
    (14958, "Mother West Wind Why Stories"), (25301, "The Adventures of Danny Meadow Mouse"),
    (15281, "Uncle Wiggily's Adventures"), (28885, "Alice's Adventures in Wonderland"),
    (26998, "Peter Pan in Kensington Gardens"), (17034, "English Fairy Tales"),
    (11027, "Grimm's Fairy Stories"),
]

# ---- fetching ----------------------------------------------------------------------------


def fetch(url, dest=None, tries=8):
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    for k in range(tries):
        try:
            with urllib.request.urlopen(req, timeout=120) as r:
                if dest is None:
                    return r.read()
                with open(dest + ".part", "wb") as f:
                    while True:
                        b = r.read(1 << 20)
                        if not b:
                            break
                        f.write(b)
                os.replace(dest + ".part", dest)
                return None
        except Exception as e:
            print(f"   (waiting: {str(e)[:70]})", file=sys.stderr)
            time.sleep(10 * 2 ** k)
    raise SystemExit("couldn't fetch " + url)


def api(params):
    params = dict(params, format="json", formatversion="2")
    d = json.loads(fetch(API + "?" + urllib.parse.urlencode(params)))
    time.sleep(3)
    return d


def ext_of(url):
    """A file's type from its address (Commons adds "?utm_source=..." to some now)."""
    return url.split("?")[0].rsplit(".", 1)[1].lower()


def clean(s):
    return html.unescape(re.sub(r"<[^>]+>", "", s or "")).strip()


FREE = re.compile(r"^(public domain|pd\b|pdm|cc0)", re.I)


# Commons' answers, kept between runs (Commons limits how often it's asked).
SAVED = os.path.expanduser("~/.cache/theos-family/commons.json")
RECORDS = json.load(open(SAVED)) if os.path.exists(SAVED) else {}


def look_up(titles, width=None):
    """Commons' records of many files, 25 to a request (Commons limits how often it's asked)."""
    titles = [t for t in titles if t not in RECORDS]
    for k in range(0, len(titles), 25):
        part = titles[k:k + 25]
        p = {"action": "query", "titles": "|".join(part), "prop": "videoinfo", "viprop": "url|size|extmetadata|derivatives"}
        if width:
            p = {"action": "query", "titles": "|".join(part), "prop": "imageinfo", "iiprop": "url|size|extmetadata", "iiurlwidth": width}
        d = api(p)["query"]
        # (Commons answers with each title as it stores it.)
        named = {n["to"]: n["from"] for n in d.get("normalized", [])}
        for page in d["pages"]:
            RECORDS[named.get(page["title"], page["title"])] = page
        with open(SAVED + ".part", "w") as f:
            json.dump(RECORDS, f)
        os.replace(SAVED + ".part", SAVED)


def commons(title, width=None):
    """A Commons file's record: licence, author, credit, its URLs (and a thumbnail)."""
    if title not in RECORDS:
        look_up([title], width)
    page = RECORDS[title]
    info = (page.get("videoinfo") or page.get("imageinfo") or [None])[0]
    if info is None:
        raise SystemExit(f"{title}: not on Commons")
    em = info.get("extmetadata", {})
    lic = clean(em.get("LicenseShortName", {}).get("value"))
    if not FREE.match(lic):
        raise SystemExit(f"{title}: licence is {lic!r}, not public domain or CC0")
    return {
        "licence": lic,
        "artist": clean(em.get("Artist", {}).get("value")),
        "credit": clean(em.get("Credit", {}).get("value")),
        "date": clean(em.get("DateTimeOriginal", {}).get("value")),
        "url": info["url"], "size": info.get("size", 0), "page": info.get("descriptionurl", ""),
        "thumb": info.get("thumburl"),
        "derivatives": {d.get("transcodekey") or "": d["src"] for d in info.get("derivatives", [])},
    }


def tidy(s):
    """Commons' fields without Wikipedia's footnote marks and date codes."""
    s = re.sub(r"\[\d+\]", "", s)
    s = re.sub(r"date QS:\S+", "", s)
    return re.sub(r"\s+", " ", s).strip()


def credit_line(name, rec):
    who = tidy(rec["artist"] or rec["credit"])
    date = tidy(rec["date"])
    return f"{name}\n    {who[:200]}{' (' + date[:40] + ')' if date else ''}\n    {rec['licence']}; {rec['page']}\n"


# ---- the folders -------------------------------------------------------------------------


def videos(out):
    os.makedirs(out, exist_ok=True)
    credits = []
    look_up([t for t, _ in VIDEOS])
    for title, name in VIDEOS:
        rec = commons(title)
        d = rec["derivatives"]
        # Up to 480 lines in VP9 where Commons made that; else its original if it's small, or
        # its 360-line copy: about 20 to 50 MB for a 7-minute cartoon.
        # (Commons names its 360-line copies .mp4 or .mov, by when it made them.)
        small = [k for k in d if k.startswith("360p.") and not k.endswith(".mpd")]
        if "480p.vp9.webm" in d:
            url = d["480p.vp9.webm"]
        elif rec["size"] <= 60_000_000 or not small:
            url = rec["url"]
        else:
            url = d[small[0]]
        dest = os.path.join(out, f"{name}.mp4")
        if not os.path.exists(dest):
            print("  ", name, flush=True)
            src = os.path.join(SOURCES, "Videos", f"{name}.{ext_of(url)}")
            os.makedirs(os.path.dirname(src), exist_ok=True)
            if not os.path.exists(src):
                fetch(url, src)
                time.sleep(3)
            smaller(src, dest)
        credits.append(credit_line(name, rec))
    return credits


def smaller(src, dest):
    """A film made smaller for the pack: H.264 (which Theos decodes itself, on any computer)
    at up to 480 lines, the film grain smoothed a little first (old prints are grainy, and
    grain is most of what an encoder spends its bits on), AAC sound. About 4 MB a minute:
    40% less than Commons' copies, which look the same at this size."""
    import subprocess
    cmd = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-i", src,
           "-vf", "hqdn3d=3:3:6:6,scale=-2:'min(ih,480)'", "-c:v", "libx264", "-preset", "veryfast", "-crf", "29",
           "-profile:v", "high", "-level", "3.1", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "96k",
           "-movflags", "+faststart", dest + ".part.mp4"]
    subprocess.run(cmd, check=True)
    os.replace(dest + ".part.mp4", dest)


def songs(out):
    os.makedirs(out, exist_ok=True)
    credits = []
    look_up([s for s, _, _ in SONGS if isinstance(s, str)])
    for n, (src, name, artist) in enumerate(SONGS, 1):
        if isinstance(src, tuple):
            _, item, file, who = src
            url, ext = f"https://archive.org/download/{item}/{file}", "mp3"
            line = f"{name}\n    Sung by {who}; public domain (LibriVox); https://archive.org/details/{item}\n"
        else:
            rec = commons(src)
            orig = ext_of(rec["url"])
            # (MIDI and FLAC: Commons' MP3 of it; the rest as uploaded.)
            if orig in ("mid", "midi", "flac", "wav"):
                url, ext = rec["derivatives"]["mp3"], "mp3"
            else:
                url, ext = rec["url"], orig
            line = credit_line(name, rec)
        dest = os.path.join(out, f"{n:02d} {name}.{ext}")
        if not os.path.exists(dest):
            print("  ", name, flush=True)
            fetch(url, dest)
            time.sleep(2)
            tag(dest, name, artist, n, len(SONGS))
        credits.append(line)
    return credits


def tag(path, title, artist, n, of):
    """The song's title, artist, track and the album, so Music shows them together (FFmpeg
    copies the sound as it is)."""
    import shutil, subprocess
    if not shutil.which("ffmpeg"):
        return
    tmp = path + ".tag." + path.rsplit(".", 1)[1]
    cmd = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-i", path, "-map", "0:a", "-c", "copy",
           "-metadata", f"title={title}", "-metadata", f"artist={artist}", "-metadata", "album=Family Songs",
           "-metadata", "album_artist=Various artists", "-metadata", f"track={n}/{of}", tmp]
    if subprocess.run(cmd).returncode == 0:
        os.replace(tmp, path)
    elif os.path.exists(tmp):
        os.remove(tmp)


def photos(out):
    os.makedirs(out, exist_ok=True)
    credits = []
    look_up([t for t, _ in PHOTOS], width=2560)
    for title, name in PHOTOS:
        rec = commons(title, width=2560)
        url = rec["thumb"] or rec["url"]
        dest = os.path.join(out, f"{name}.{ext_of(url)}")
        if not os.path.exists(dest):
            print("  ", name, flush=True)
            fetch(url, dest)
            time.sleep(2)
        credits.append(credit_line(name, rec))
    return credits


def books(out):
    os.makedirs(out, exist_ok=True)
    credits = []
    for n, name in BOOKS:
        dest = os.path.join(out, f"{name}.epub")
        if not os.path.exists(dest):
            print("  ", name, flush=True)
            fetch(f"https://gutenberg.pglaf.org/cache/epub/{n}/pg{n}-images-3.epub", dest)
            with open(dest, "rb") as f:
                if b"mimetypeapplication/epub+zip" not in f.read(64):
                    raise SystemExit(f"Project Gutenberg's book {n} isn't an EPUB")
            time.sleep(2)
        credits.append(f"{name}\n    Project Gutenberg e-book {n}: https://www.gutenberg.org/ebooks/{n}\n")
    return credits


README = """The Theos Family Pack
=====================
Cartoons and short films, songs and music, photos, and children's books with their pictures,
for Theos (https://github.com/PadenJohnson/Theos). All of it is in the public domain in the
United States, or given to it by its makers (CC0); where each thing comes from is in
CREDITS.txt in its folder.

To use it: copy the four folders (Photos, Videos, Music, Books) onto a USB stick and plug it
in: Videos, Music and Books play and show what's on it, and Photos' Import brings the photos
in. To keep everything on the computer, copy the folders into Theos storage with Files.
"""


def main():
    os.makedirs(CACHE, exist_ok=True)
    parts = [("Videos", videos), ("Music", lambda d: songs(os.path.join(d, "Family Songs"))), ("Photos", photos), ("Books", lambda d: books(os.path.join(d, "Children's Books")))]
    for folder, make in parts:
        print(folder, flush=True)
        d = os.path.join(CACHE, folder)
        credits = make(d)
        head = {"Books": "Children's books with their pictures, as Project Gutenberg (https://www.gutenberg.org) publishes\nthem: in the public domain in the US, each with the Project Gutenberg License inside, under\nwhich it may be copied and given away freely.\n\n"}.get(folder, "")
        with open(os.path.join(d, "CREDITS.txt"), "w", encoding="utf-8") as f:
            f.write(head + "\n".join(credits))
    with open(os.path.join(CACHE, "Read me.txt"), "w", encoding="utf-8") as f:
        f.write(README)
    if "--no-zip" in sys.argv:
        return
    os.makedirs(os.path.join(ROOT, "dist"), exist_ok=True)
    zpath = os.path.join(ROOT, "dist", "theos-family-pack.zip")
    # (Stored, not compressed: films, songs, photos and books are compressed already.)
    with zipfile.ZipFile(zpath + ".part", "w", zipfile.ZIP_STORED) as z:
        for base, _, files in sorted(os.walk(CACHE)):
            for f in sorted(files):
                if f.endswith(".part"):
                    continue
                full = os.path.join(base, f)
                z.write(full, os.path.relpath(full, CACHE))
    os.replace(zpath + ".part", zpath)
    print(f"{zpath}: {os.path.getsize(zpath) / 1e6:.0f} MB")


if __name__ == "__main__":
    main()
