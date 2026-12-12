# What Theos does

Everything Theos can do today, app by app. The [README](../README.md) has the short
version and screenshots; [graphics.md](graphics.md) and [hardware.md](hardware.md) follow the
drivers being written for real PCs.

Things marked *waiting for a try* work in the test machine (QEMU) and are written for real
hardware, but haven't been confirmed on a real PC yet.

## Desktop

- **The look** (new): the same windows, dock and menus, drawn with light and depth. The dock,
  the Applications menu, the right-click and power menus, the reading bar and the notices
  are frosted glass: the picture behind them blurred and lifted towards light, so the
  desktop's colours glow softly through; a window's title bar takes a hint of what's behind
  it too. Windows, menus and dialogs cast two soft shadows from a light above (a wide one and
  a close one, more for the window in front). The app icons are lit as cushions: a
  bevelled edge, a soft highlight where the light falls, a fine shadow under each symbol.
  Behind a dialog or the PIN pad the desktop is blurred rather than just dimmed, and dark
  frosted glass behind "Who's using the computer?". Windows and menus fade in (about a
  seventh of a second) instead of popping up. Dark colours turn the glass dark too.
  Shadows (new) fall off as a real shadow does (the shape blurred: half dark at its edge,
  fading with no visible end), and the fades follow one easing curve (quick at first,
  settling gently).
- **Quicker drawing** (new): frosted glass and shadows are drawn again only when what's
  behind them changes, pixels are mixed four at a time, and typing or scrolling in the window
  in front draws only that window (a menu open: about 6 ms a redraw instead of 41 in the
  test emulator; a key typed in Notes 3.4 ms instead of 11.8). On Intel graphics (Sandy
  Bridge to Broadwell; not yet tried on hardware) the graphics chip does more itself: the
  night light by its colour tables, the pointer on its own plane, and the second monitor
  shown without tearing. On Sandy and Ivy Bridge (new; works on a Latitude E6530's Ivy Bridge) the chip's
  blitter puts the desktop on the screen: the processor no longer writes the graphics memory
  itself, only once the blitter passed its start-up test (filled and copied rectangles checked
  pixel by pixel, a strip of the screen copied that must match).
- **Scrolling glides** (new): the mouse wheel moves a list smoothly to its place instead of
  jumping (a spring: another turn of the wheel before it gets there carries on from where it
  is, a little faster), in every app with a scroll bar.
- **Highlight colour** (new, Settings > Appearance): Theos's blue, or one picked out of the
  background: its most colourful main colour, made as vivid and light as a highlight should
  be and dark enough for white text on it to read as well as on the blue. Buttons, switches,
  the dock's Applications button, what's chosen in the menu and the apps all take it.
- **Night light** (new, Settings > Display): warmer colours in the evening (from 9 pm to 7
  am, easing in over the half hour before and out over the half hour after), **at sunset**
  (new: from sunset to sunrise where the computer is, Settings > Date & time, easing in and
  out the same way; worked out offline from the date and the town) or all the time,
  warm, warmer or warmest (the screen's white as the light of a 4500 K, 3400 K or 2700 K lamp:
  white becomes (255, 200, 132) at Warmer). Turning it on or off fades over a couple of
  seconds; the pointer warms with everything else; screenshots keep their true colours.
- Starting up: a sunrise over calm water with "Theos", a progress bar and, in plain words,
  what's happening ("Looking for disks, USB drives and the keyboard and mouse..."). Once the
  processor's other cores are awake one of them keeps the bar moving smoothly (it creeps on
  through long steps), so the PC never looks stuck.
- A nature photo (five built in: autumn, sunset, forest, field, snow; free CC0 photos, see
  [assets/wallpapers/CREDITS.md](../assets/wallpapers/CREDITS.md)), a soft colour, or one of
  your own photos ("Desktop picture" in Photos) behind a big clock whose colour adapts to the
  picture, with today's date, holidays and calendar events under it.
- **Carry on** cards above the dock: the last video you watched, book you read, document you
  worked on and song you played, each a click away ("Carry on reading: Little Women"). The
  video starts where you stopped and the book opens at your page. (Kept in Recent.txt.)
- A floating dock that holds only what's in use: the Applications button, the apps that are
  open (each with a mark under it, a longer one for the app in front; point at one to see its
  name), the battery on laptops, the clock and the power button. With two monitors every screen has one; right-click it for its options:
  the taskbar on every screen, the date, the 24-hour clock, and the way to the sound and
  screen settings.
- A centred Applications launcher kept tidy: it opens on about a dozen tiles — the apps used
  most (Photos, Mail, Files, Calendar) and folders that gather the rest by what they're for
  (Photos & Video, Music & Sound, Documents, Reading, Drawing & 3D, Games, Everyday, This
  computer), instead of every app at once. Start typing to find any app by name, wherever it
  lives; a folder opens to its apps with a Back tile.
- "Where did my window go?": while any window is open the taskbar has a Bring all windows
  back button (two little windows, after the open apps; also in the taskbar's right-click
  menu). It closes any open menus, shows minimized windows again and stacks every window in
  the middle of the screen with its title bar showing, and says how many came back. A
  window can't be dragged off the desktop: at least 200 pixels of it stay on screen.
- Several apps open at once in rounded windows that move, minimize and maximize, and change
  size by dragging any side or corner (the pointer turns into a double arrow there; each app
  has a smallest size it still fits in). Smooth Noto Sans and Noto Serif fonts throughout.
- Right-click the desktop for quick ways to the background, screens, sound, screensaver, date
  and time, text size and spelling settings.
- The power button: turn off the screen, restart, shut down (ACPI, with a confirmation).

## Photos

- Thumbnail grid, full-screen viewer, and a Lightroom-style editor: histogram, Auto, Light
  (exposure, contrast, highlights, shadows, whites, blacks), Color (temperature, tint,
  vibrance, saturation, black & white), Effects (clarity, vignette, sharpen, fade), 12 presets
  with live previews, before/after, crop with print shapes, rotate and straighten, undo; save
  as a copy, or replace with the original kept for Revert.
- **Straighten a page** (new, in Crop): a page, a recipe, a painting, a sign or a screen
  photographed at an angle, seen square on. Theos finds the page's corners itself (what's
  lighter than the table it lies on) and puts a dot on each; drag any that are off, then
  Flatten. The page comes out its true shape (worked out from how its sides converge, as a
  camera saw it: a letter-size page photographed at an angle came out within 0.6% of its
  real proportions), as big as its longer sides; crop and straighten still work on it, and
  "Adjust the page" or "Undo the page" later.
- **Level horizon** (new, in Crop): one click turns a photo so its horizon is level, or its
  walls, doors and lamp posts upright, as Straighten would by hand: its strongest straight
  lines near level or upright are found (a sloping field or a diagonal roof doesn't count) and
  measured. Photos turned by known angles came back level within a quarter of a degree; a
  photo with nothing straight in it (a forest, snow) is left alone, and it says so.
- **Glow and background blur** (new, in Effects): Glow lets the light parts of a photo bloom
  softly; Background blur keeps what you click sharp and blurs more and more away from it,
  as a portrait lens does (click the photo where it should stay sharp).
- **Auto white balance** (new, in Color): the colour of the light a photo was taken in
  (lamps, shade, a cloudy day) worked out from the photo and taken out. Temperature works in
  kelvin now (as the eye judges a light's colour), and cooler undoes warmer exactly: a page
  lit by a 3800 K lamp came out white.
- Turning and straightening (new) keep the photo sharper (each pixel from the 16 round it,
  not 4), and a small photo enlarged for printing is sharper too.
- **Zoom** (new): the mouse wheel over the photo zooms in and out round the pointer, as do
  the - and + buttons in its corner (and the - and + keys); the middle button (or Z) goes
  between fitting the window and the photo's own pixels one to one. Zoomed in, the photo
  is decoded again at up to 3072 pixels across, so the detail is the photo's own; a small
  map in the corner shows where you are (click or drag in it to go elsewhere), and
  dragging the photo moves it round (in the Fix tab, where dragging paints, hold Space, or
  use the arrow keys). Every edit shows zoomed in as it will be saved.
- **Noise reduction** (new, in Effects): the grain of a photo taken in poor light taken
  out, keeping edges sharp (each 8 by 8 block of the photo turned into its cosines, those
  too faint to be anything but noise dropped). How much noise there is is measured from the
  photo itself, so the slider does the same on a small copy and the full photo; zoom in to
  see it.
- **Fix** (new), the editor's sixth tab:
  - **Remove spots**: paint over a spot, a wire, a sign or a stranger (the brush's circle
    follows the pointer; [ and ] make it smaller and bigger). Theos looks at every place
    nearby at once for the one whose surroundings match what's round the spot, covers the
    spot with it and blends it in, so the light and colour meet with no edge (it grows a
    little over the thing's edge if the painting stopped short of it). For a big thing
    where no one place fits all round it (in leaves, waves, gravel), the cover is built up
    instead from many small pieces that each fit their neighbours, as Content-Aware Fill
    does. "Try another cover" takes it from the next best place (for a big thing it goes
    back and forth between the two ways, so you can see both); Undo takes a spot back.
    Zoom in to paint small spots exactly. Spots stay where they were painted when the photo
    is turned or cropped, and are made again at full size when saving.
  - **Dust and hairs**, for scanned old prints and slides: small light or dark specks and
    thin hairs that stand out far more than the photo's grain are found and filled smoothly
    from their edges. Left alone: things too big to be dust (a lamp post, a wire across the
    picture), small things that come in crowds (leaves, gravel) and things joined to
    something bigger (a bird's wing, a mast). A far-off bird alone in the sky looks just like
    dust, so check with Before / after; a hair lying over leaves is left for the brush.
  - **Faded colours**, for old prints gone pale and red or yellow: each colour stretched to
    its own full range, and grey made grey again.
- **By date**: your library shows the newest photos first under a heading for each month
  ("November 2026"), by the day each photo was taken (read from the photo itself, as cameras
  and phones write it; else the file's date). "By date" / "By name" switches to the order by
  folder and name and back. **On this day** appears when you have photos taken on today's
  date in earlier years, and shows just those. The viewer's title says when the photo was
  taken. (The dates found are kept in PhotoDates.txt, so the order is right from the start
  next time.)
- Opens every common photo type: JPEG, PNG, HEIC/HEIF (iPhone), WebP, GIF (first frame), TIFF,
  BMP, camera RAW (CR2, CR3, NEF, ARW, DNG, RAF, ORF, RW2, PEF and more, via the full-size
  preview inside), Photoshop PSD, TGA, ICO and PBM/PGM/PPM. Photos taken sideways are turned
  upright. Edited photos save as JPEG, or PNG when they have see-through parts. Not yet: AVIF
  and JPEG XL.
- Thumbnails are decoded on every processor core at once.
- **Favorites and albums** (photos in Theos storage): a heart in the viewer marks a favorite
  (a small heart shows on its thumbnail; the Favorites tab shows them all), and "Add to album"
  puts a photo in one or more named albums (a new one from a name typed there). The Albums tab
  shows each album with its first photo; Remove album takes away the album, not its photos.
- **Search**: a box above the photos finds them by their name or their folder's as you type
  (imports are in dated, named folders, so "2024" or "vacation" works).
- **Duplicates** (new, photos in Theos storage): once every photo has been read, a
  Duplicates button shows the same photo stored twice (by its bytes) and photos that look
  alike: one made smaller, saved again as a lower-quality JPEG or as a PNG, a little
  brightened (by a 64-bit fingerprint of how it looks, worked out from its thumbnail). Each
  group has the copy to keep first (the most pixels, then the biggest file), marked Keep, and
  the others marked Delete; a click swaps them, and "Delete 1 photo" moves those marked to the
  Recycle bin (Undo brings them back). One of each group is always kept.

## Photo Frame and screensaver

Your photos full screen, one after another, fading into each other over a blurred copy of the
photo, with the time and date. Start it from the Photo Frame app, or let it start by itself
when the computer isn't used for a while (1 minute to 1 hour; photos or just a clock; 5
seconds to 1 minute per photo; mixed up or in order). Move the mouse or press a key to stop.

Four more screensavers (new), from the Experiments app, with the time and date over them:
**Swirling ink** (glowing colours squirted into dark water, curling round each other),
**A rainy pond** (raindrops and now and then a pebble on a pond with a pebbled floor),
**Planets** (the Sun and the inner planets with a comet, leaving trails) and **Mandelbrot
set** (zooming in and in towards a spot in Seahorse Valley, and out again).

## Documents

A folder in the Applications menu. Each app starts with a list of the files it opens, in Theos
storage and on USB drives: the most recently changed first, each with what kind of file it is,
where it is, when it was last changed ("Today, 3:07 PM", "Yesterday", "Nov 28") and its size.
Theos's own files (its settings, albums, places in books) aren't listed.

- **Writer**: a word processor that opens and saves Word (.docx) files: fonts and sizes, bold,
  italic, underline, colours, highlighting, headings, alignment, bullets and numbering (also
  those a Word style gives, such as "List Bullet"), page breaks, pictures, tables (Tab moves
  between cells), undo, printing and Save as PDF. **Find** (Ctrl+F) selects the next place a
  word is; with "Replace with" filled in (Ctrl+H), Replace changes that one and All every one
  (one Undo puts them all back). Text boxes and drawings made in Word aren't shown yet.
  Justified paragraphs have their lines chosen for the whole paragraph, so the spaces
  come out even, squeezed a little where that saves a loose line. New: the toolbar is in
  tabs and wraps onto another row on a narrow window, so every button is on screen at any
  size (before, the last ones ran off the right of Writer's own window):
  - **Home**: everything above, and superscript and subscript (E = mc², H₂O), and line
    spacing (single, 1.15, 1.5, double) with space after paragraphs on or off.
  - **Insert**: pictures, tables, page breaks, and **equations**: typed in one line as you'd
    say them (`x = (-b +- sqrt(b^2 - 4ac))/(2a)`, `sum_(i=1)^n i^2`, `int_0^1 x^2 dx`,
    `\alpha <= \beta`) and set as a book prints them, with fractions, roots, raised and
    lowered parts, summation and integral signs with their limits, and brackets that grow;
    a preview shows it while you type, and a double click on one changes it. They're kept
    in Word files as Word's own equations (Office Math). **Page number** and **Date** put in
    fields that keep themselves right, and **Contents** puts in a table of contents listing
    the Heading 1, 2 and 3 lines with dotted lines to their page numbers: it keeps itself up
    to date as you write (move a heading to another page and its number follows), and Word
    sees it as its own table of contents.
  - **Page**: Letter, A4 or Legal paper, the page turned sideways, margins (normal, narrow,
    moderate, wide), a header and a footer (`{page}` and `{pages}` in them are the page
    number and how many), and page numbers at the bottom, bottom right, top right or as
    "Page 1 of 2". Undo puts any of these back.
  - **Table** (when the cursor is in one): rows above and below, columns left and right,
    deleting rows, columns or the table, and **Formula**: `=SUM(ABOVE)`, `=AVERAGE(LEFT)`,
    `=B2*C2` or any of the spreadsheet's 267 functions, worked out by the spreadsheet's own
    engine and kept right as the numbers change (Word's table formulas, kept as Word's
    fields in the file).
  Symbols the text fonts don't have (∑ ∫ √ ≤ ≥ ≠ ∞ and arrows) come from a maths font now,
  on screen and in PDFs, in every app.
- **Spreadsheets**: opens and saves Excel (.xlsx) and CSV files from Theos storage or USB
  drives. Formulas recalculated as you type, 267 functions: sums and counts (SUM,
  AVERAGE, SUMIF, SUMIFS, COUNTIFS, SUMPRODUCT, SUBTOTAL), looking things up (VLOOKUP, XLOOKUP, INDEX,
  MATCH), dates (YEAR, WEEKDAY, EDATE, DATEDIF, and new: WEEKNUM, ISOWEEKNUM, YEARFRAC,
  NETWORKDAYS and WORKDAY with holidays), text (TEXT, FIND, SUBSTITUTE, TEXTJOIN, and new:
  TEXTBEFORE, TEXTAFTER, FIXED, DOLLAR, CHAR, CLEAN), statistics (MEDIAN, RANK, STDEV, and
  new: MODE, GEOMEAN, SKEW, KURT, COVARIANCE, PERCENTRANK, TRIMMEAN), tests (IF, IFS,
  IFERROR, ISBLANK) and loans (PMT, FV, PV, and new: CUMIPMT, CUMPRINC, EFFECT, the
  depreciations SLN, SYD, DB and DDB); whole numbers (new: GCD, LCM, FACT, COMBIN, number
  bases, Roman numerals); trend lines (SLOPE, INTERCEPT, RSQ, CORREL, FORECAST, STEYX, and
  LINEST and TREND for one or several x's, with LINEST's statistics, and new: the
  exponential LOGEST and GROWTH) and matrices (MMULT, MINVERSE, MDETERM, TRANSPOSE; a whole
  matrix inside SUM or INDEX, its first number on its own, as Excel before dynamic arrays);
  whole columns (A:A) work as ranges. **New: help while you type a formula**: the functions
  whose names start with what you've typed are offered (Tab or Enter takes one), and inside
  a function's brackets what it takes is shown with the part you're typing in bold;
  **Insert > Function** lists all 267 by kind, each with what it does. Brackets left open
  are closed for you. The toolbar is in tabs (new), wrapping onto more rows on a narrow
  window:
  - **Home**: bold, italic, underline and strikethrough (new), text sizes 8 to 48 (new; the
    row grows to fit), text and fill colours, borders (new: all, outside, bottom, a thick
    box, none), alignment, wrapping long text onto more lines in its cell (new), number
    formats (money, percent, dates as the file wrote them: "9 March 1984", "Fri", "2:05
    PM"), column widths, and the rows-and-columns menu.
  - **Insert**: **charts** (new): column, bar, line, area, pie and scatter (x-y) charts of
    the selected cells (the first row and column of words name the series and the
    categories, as in Excel), with axes in round steps and, on request, a trend line (the
    straight line that fits best, with its equation and R²); drag one to move it or its
    corner to size it, change its kind, title and legend, and it's kept in Excel files as
    Excel's own chart, and printed whole on a page. Also Function, Sum, today's date, and
    joining or splitting cells.
  - **Data**: A-Z and Z-A, Goal Seek, and **Series down / across** (new): the cells you
    start carried on as a pattern.
  - **View** (new): keep the top row, the first column, or the rows above and columns left
    of the cursor in view while the rest scrolls; kept in Excel files.
  **The fill handle** (new): drag the small square at a selection's corner and what's in it
  carries on: numbers along the straight line that fits them best (1, 2 makes 3, 4, 5),
  dates by days or, on the same day of the month, by months, "Item 1" to "Item 2", Mon to
  Tue, January to February; formulas follow. Drag a column's (or row's) edge to resize it,
  or double-click it to fit what's in it. Undo and Redo (new), several sheets, copy/paste,
  Ctrl+D and Ctrl+R to copy down and across, and printing. **Sum** adds up the numbers above
  (or a sum under each selected column); **A-Z** and **Z-A** sort the list the cursor is in by
  its column, keeping each row together and leaving headings and totals where they are;
  **Find** (Ctrl+F) jumps to the next cell with what you type. The right mouse button (or
  "Rows") cuts, copies, pastes, and puts rows and columns in or takes them out, with every
  formula (and chart) following the cells it pointed at. Cells joined in Excel stay joined;
  pictures in Excel files aren't kept when saving. **Loans, investments and chances**:
  NPV, IRR, XNPV, XIRR, RATE, NPER, IPMT and PPMT (the rate worked out backwards), and
  NORM.DIST, NORM.INV, T.DIST, T.INV, CHISQ.DIST, BINOM.DIST, POISSON.DIST, EXPON.DIST,
  CONFIDENCE, PERCENTILE, QUARTILE, ERF and GAMMALN with their older names: each function
  checked against Excel's examples or SciPy's and numpy-financial's answers.
  **Goal Seek**: click a cell with a formula, then Goal Seek, type what it should come
  to and which cell may change ("make the payment 200 by changing the rate"): Theos finds the
  number (a loan of 8,000 over 48 months at 200 a month: 9.24% a year) and puts it in; Undo
  takes it back.
- **PDF**: view any PDF, add text, draw, highlight, sign with the mouse, turn/move/delete
  pages, add pages from other PDFs or photos, save and print; "PDF from photos" makes new PDFs.
  Thick lines (new) have the corners the PDF asks for (mitred to a point, round or bevelled)
  and their curves are as smooth at any zoom.
  Opens protected PDFs that have no open password, and scanned (fax-style) pages. JPEG 2000
  and JBIG2 pictures in PDFs show as grey boxes for now.
- **Text Editor**: plain text and code files, keeping their encoding and line endings; wrap,
  find and replace, bigger text, printing.
- **Spelling**, in every app where you type: Writer, the Text Editor (on for .txt and .md
  files; the Spelling button turns it on or off), spreadsheet cells, calendar events and video
  titles. Mistakes get a red wavy line; right-click one (or press F7, Shift+F10 or the Menu
  key) for suggestions (typos and sound-alike spellings: "recieve" -> receive, "partee" ->
  party, "fone" -> phone), Add to dictionary or Ignore. F7 also jumps to the next mistake.
  English (US) or English (UK) in Settings, or off. Added words are kept in Theos storage
  (Dictionary.txt) and backed up. The dictionary is SCOWL's (about 92,000 words, names and
  abbreviations).

## Videos

- Every video in Theos storage, on USB drives and on phones, with a picture of each; plays
  phone, camera, computer, DVD/TV and web videos with sound: click the picture to pause or play
  (a big sign shows which; double-click for full screen), drag along the bar to jump, arrow
  keys for 10 seconds, volume.
- Carries on where you stopped: a video left part way (past the first 15 seconds, before the
  last 30) starts from there next time, with a note saying so (Home starts it from the
  beginning), and its picture in the list has a red line showing how far you got. The places
  are kept in Theos storage (Videos.txt).
- Smooth playback: the pictures are decoded on a processor core of their own, a few ahead of
  time, so the mouse and the sound never wait for them; only the picture is drawn again and
  sent to the screen, converted and scaled on every other core. Sound and picture keep to the
  same clock: the picture follows exactly what the speakers have played, and after a jump the
  sound waits for the picture so they start together. How it's keeping up goes to the log
  every 10 seconds.
- Files: MP4/MOV/3GP, MKV, WebM, AVI, Ogg video (.ogv), MPEG-TS (.ts/.m2ts/.mts) and MPEG-PS
  (.mpg/.vob).
- Pictures: H.264, HEVC/H.265 (iPhone "High Efficiency", 8 and 10-bit), MPEG-1/2, MPEG-4 Part 2
  (Xvid, DivX 4/5), DivX 3 (Microsoft MPEG-4 v3), H.263, VP8, VP9 (8, 10 and 12-bit), Theora
  (the Ogg videos Wikipedia and Wikimedia Commons used for years) and Motion JPEG.
- Sound: AAC, MP3, MP2, AC-3 and E-AC-3 (Dolby Digital and Dolby Digital Plus), DTS, AMR and
  AMR-WB (old phones' 3GP videos), Vorbis, Opus and PCM; surround is mixed to stereo. DTS-HD
  and 7.1 E-AC-3 play their main 5.1 part.
- All with Theos's own decoders, checked against FFmpeg frame by frame and sample by sample
  (tools/mediatest). Not yet: WMV/VC-1, AV1, RealVideo.
- **VP9 on several cores** (new): a VP9 picture is made of columns ("tiles": four at 720p and
  1080p as most files are made), and Theos now decodes each column on a core of its own,
  with the smoothing of a finished row going on beside the next row's decoding. The
  pictures are the same as before, bit for bit (and as FFmpeg's). It came from a film that
  didn't keep up on a Latitude E6530: Steamboat Willie at 1296x1080 needs 24 pictures a
  second and got about 21 from one core. Measured so far on a Raspberry Pi 4's four cores
  (the decoder as a program there): that film 9.1 pictures a second on one core, 22.9 on
  four; a 720p clip 28.7 and 56.8. Not yet measured on the laptop.
- Fixed: H.264 videos whose scaling matrices come with the picture's settings but not the
  sequence's (x264's `cqm=jvt`, some broadcast and disc encoders) were decoded with flat
  matrices where the standard says its default ones: a badly wrong picture (12.7 dB against
  FFmpeg). Now exact, as the others.
- H.264 decoded by the graphics chip's video engine (new; Intel Ivy Bridge, "Quick Sync"; its
  start-up test passes on a Latitude E6530, a whole film there is still to be tried): only once it decoded a test clip exactly as Theos's own decoder does,
  and each video's first 48 pictures are decoded both ways and compared; if one differs,
  Theos's own decoder carries straight on.
- A classic to try it with: Steamboat Willie (1928), public domain in the US since 2024 (still
  under copyright in some countries, such as Germany; Mickey Mouse is a Disney trademark).
  `tools/get-steamboat-willie.sh` downloads the 1080p VP9 version from Wikimedia Commons and
  can copy it into a stick's Theos storage (Videos folder). Theos's decoder plays it frame for
  frame the same as FFmpeg.

## Music

- Every song in Theos storage, on USB drives and on phones, plus seven demo songs on a new
  Theos stick (they stay with the PC after installing): The Entertainer, The Stars and Stripes
  Forever, Canon in D, Morning Mood, In the Hall of the Mountain King, Rachmaninoff playing the
  Minute Waltz (1923) and Gershwin playing Rhapsody in Blue (1924), all public domain; see
  `tools/make-demo-music.sh` for where they come from.
- A search box: type a few letters of a song's title, its artist or its album (just start
  typing; Space still plays and pauses) and the list shows only those; Enter plays them, Esc
  clears the search.
- **Playlists**: your own lists of songs, in a fourth tab. A song's menu (the "..." at the end
  of the selected song's row, or a right click) has "Add to a new playlist...", "Add to"
  each playlist you have, and, inside a playlist, "Remove from this playlist"; a playlist plays
  in its own order and can be deleted (press twice) without touching its songs. Kept in
  Playlists.txt.
- **Play next**, in the same menu, puts a song straight after the one playing; the player bar
  says what's coming ("Next: Canon in D").
- Songs by title, artist, album or length (click a heading to sort); albums with their
  covers; artists. Titles, artists, albums, years, track numbers and covers come from the
  files' own tags (ID3 in MP3s, MP4 tags in M4As from iTunes and phones, Vorbis comments in
  FLAC, Ogg and Opus, WAV, AIFF and CAF tags), or a folder.jpg beside the songs (as Windows Media
  Player left them).
- A player bar: previous, play/pause, next, the position (drag to jump), shuffle, repeat (all
  or one song) and volume; double-click a song to play it and the ones after it. One song runs
  straight into the next, and it keeps playing with other windows in front. Space plays and
  pauses; the arrow keys choose a song or jump 10 seconds.
- **Speed** (new): the button beside shuffle plays at 1.25, 1.5 or 0.75 times the speed,
  without going higher or lower (to learn a tune, follow a lesson, or hear words more slowly).
- **The sound's spectrum** (new): bars under the volume rise and fall with the bass, the
  middle and the treble of what's playing, in step with it.
- Plays MP3 (and MP2), AAC/M4A, Apple Lossless (ALAC: the M4As iTunes and Music rip CDs into,
  16 to 32-bit, up to 8 channels; also in Apple's .caf files and Matroska), FLAC (up to
  24-bit and 192 kHz), Ogg Vorbis, Opus, WAV, AIFF, CAF, AMR, AC-3 and DTS, all with Theos's
  own decoders, checked against FFmpeg sample by sample (the lossless ones come out exactly
  the same). Sound at other rates is changed to 48 kHz with a 64-tap windowed-sinc filter. Not
  yet: Windows Media (WMA) and HE-AAC's high band.
- Starting a video or the Sound Editor pauses the music, and the other way round; game sounds
  stay quiet while music plays.

## The Family Pack (new)

- Comes with Theos (since 2026-12-11): the USB images carry it in the boot partition's
  `family` folder, and the first time Theos has storage it copies it in, in the background
  ("Adding the Family Pack's photos, films, songs and books to Theos storage..."): the photos
  in Photos (a "Family Pack" folder), the films in Videos, the songs in Music ("Family
  Songs") and the books in Books ("Children's Books"). From then on they're the family's own,
  to keep or delete (what's deleted doesn't come back: `Family Pack.txt` in Theos storage
  notes it was done), and installing Theos on a computer takes them along. Nothing already in
  storage is replaced; a copy that stopped part way goes on at the next start.
- Also a download of its own (the release "family-pack", for sticks made by hand or before):
  25 cartoons and
  short films (Steamboat Willie and Mickey's other early cartoons, the Silly Symphonies'
  Skeleton Dance and seasons, Oswald, Felix the Cat, Gertie the Dinosaur, three of the 1940s
  Superman cartoons, Popeye Meets Sindbad, A Trip to the Moon, Buster Keaton's One Week,
  Charlie Chaplin's The Rink), 29 songs and pieces of music (nursery songs, carols, the
  Teddy Bears' Picnic, Brahms's Lullaby, the Can-Can, Vivaldi's Spring, Sousa marches...), 26
  photos (Earthrise, the Moon, Saturn, galaxies, the northern lights, and animals from a red
  panda to a sloth) and 25 children's books with their pictures (more of Beatrix Potter's
  tales, The Aesop for Children, Raggedy Ann, fairy tales, Alice and Peter Pan with Arthur
  Rackham's pictures...). All in the public domain in the US (or given to it, CC0), with
  where each one comes from in its folder. Copy its folders onto a USB stick: Videos, Music
  and Books play and show what's on it, and Photos' Import brings the photos in; or copy them
  into Theos storage with Files. Left out on purpose: cartoons of the time with racist
  caricatures, or smoking and drinking gags. Made by `tools/make-family-pack.py`.

## Kids mode

- Settings > Kids: a grown-up chooses a four-digit PIN (typed twice, on a big keypad) and
  which apps kids may use: Photos, Videos, Music, Paint, Books, the Encyclopedia, the games,
  Calculator, Show me how and Experiments at first, Photo Frame, Calendar, Writer, Text
  Editor, Clock and Notes if wanted.
- With kids mode on, the Applications menu shows only those; Settings, Files, Disks, Import,
  Backup and Printers can't be opened, the desktop's and the taskbar's right-click menus
  don't open, and the power menu offers only Sleep.
- Family files are safe: Theos storage won't delete, rename, move or save over anything that
  was there (photos can't be edited in place, documents can't be saved over); kids can save
  new drawings and documents, and save their own again.
- Screen time (on the same page, while kids mode is on): a break every 30 minutes to 2 hours
  of use (a friendly "Time for a break" card with a five-minute countdown covers the screen
  and music, videos and reading aloud pause; ten minutes away from the computer count as a
  break), and a bedtime from 7 to 10 PM until six in the morning (an "It's bedtime" card, then
  the computer sleeps a minute later, and again if it's woken in the night). "Grown-ups: skip
  the break" and "Grown-ups: not tonight" ask for the PIN.
- A padlock in the taskbar is the way out: a click asks for the PIN (a wrong one is refused).
  Forgot it? On another computer, change the `kids=` line in Settings.txt in Theos storage
  to `kids=0`.

## People (new)

- Settings > People: each person who uses the computer gets a name and a picture (a colour
  with their initial) and, if they like, a four-digit PIN. Start with "Your name and
  picture", then "Add a person"; someone added can be a child, whose desktop starts in kids
  mode with the grown-up PIN of the person adding them.
- With two or more people, Theos asks **"Who's using the computer?"** when it starts: big
  pictures to click (or arrow keys and Enter, or the number of the place); a person with a
  PIN types it on the keypad. "Switch person" in the power menu asks again (the open windows
  close; Cancel goes back).
- Each person has their own background (their own desktop photo too), text size, pointer,
  clicks, colours, magnifier, voice and reading aloud, and kids mode with its apps and screen
  time; and (new) their own notes, contacts, calendar and reminders, favourite photos, what
  they had open lately (the desktop's Carry on cards), their places in books and videos, and
  their playlists. Shared by everyone: the photos, albums, music, videos and documents in
  Theos storage, the alarms, game scores and spelling words, and the computer's own settings
  (screens, sound output, sleep, the local network).
- **A photo as your picture** (new): open it in Photos and press My picture; a square from
  its middle (a little above, in a tall photo, where faces are) is your picture from then on,
  at start and in Settings. "No photo" in Your name and picture goes back to the colour.
- **The PIN after sleep** (new): someone with a PIN is asked for it when the computer wakes
  (or someone else can be picked); one person alone with a PIN is asked at start too.
- A PIN keeps the family out of each other's desktops; it isn't a lock on the files (anyone
  holding the stick can read those). Forgot it? On another computer, change the person's
  line in People.txt in Theos storage (the third number to 10000).
- Kept in Theos storage beside the first person's files, under the same names with the
  person's number ("Notes-2.txt", "People-2.png"), hidden in Files like Theos's own.

## Show me how

- An app of short guides, in the Applications menu (it never opens by itself): look at the
  photos on your phone, play music, print a photo, have a book read to you, make things
  bigger and easier to see, find a window that disappeared, and turn the computer off.
- Each is a few steps in large type with a picture (the phone on its cable, the app's icon in
  the Applications menu, the button to click, the reading bar, the taskbar...). Back and Next
  (or the arrow keys), and dots showing how far along it is.
- "Show me" puts a pulsing orange ring around the real button on the screen (opening the
  Applications menu when the step is about an app in it); "Read this to me" reads the step
  aloud.

## Reading aloud

- **A natural voice** (new): Theos reads with a neural voice, the kind open text-to-speech
  projects train from a real person's recordings. A new Theos stick carries one (Piper's
  "Kathleen", US English, trained on a CC0 recording set), and any Piper voice put in a
  Voices folder in Theos storage (its .onnx and .onnx.json files) is used instead. Theos runs
  the voice itself, on the processor's cores, with no internet and no graphics chip: each
  sentence is made while the one before it plays. Its pronunciation comes from a dictionary
  of 124,099 words (every word of the CMU Pronouncing Dictionary's list, as espeak-ng says
  it, the way Piper's voices were trained), with Theos's rules for words it hasn't got. An
  offline speech recogniser misheard 9% of the words of 40 standard test sentences, against
  48% for the built-in voice. The voice is found ten seconds after start and read in the
  background; a reading asked for before then waits for it. Settings > Sound > Natural voice
  shows which one and turns it off. It needs a processor with two cores or more.
- **The built-in voice**, when there's no natural one: made inside Theos as the talking
  computers of the 1980s made theirs (no voice recordings at all): English spelling turned
  into sounds by the US Navy's letter-to-sound rules
  (1976) and a list of common words they get wrong; numbers, years, money, times, ordinals,
  Roman numerals after "Chapter", abbreviations ("Dr.", "St.", "e.g.") and acronyms (spelled
  out) said as people say them; a formant synthesizer (a voice source through resonators for
  the mouth's shapes, a nasal branch, and filtered noise for s, sh, f and the bursts of p, t
  and k), with stressed syllables raised and drawn out and the pitch falling at the end of a
  sentence, or rising for a question.
- A bar above the taskbar shows the sentence being read in large type, with Back and Next (a
  sentence), Pause and Stop. Music pauses while it reads.
- Books: Read aloud from the page you're on (the page turns along, into the next chapter).
  Encyclopedia: from what's on screen to the end of the article (it scrolls along). Documents
  and Text Editor: the whole document, or what's selected.
- Settings > Sound > Reading aloud: the natural voice on or off, a lower or higher built-in
  voice, slow, normal or fast (both voices), "Read notices aloud" (the messages at the bottom
  of the screen), and Try it.
- The built-in voice sounds like a computer; with either voice, names and unusual words can
  come out wrong.

## Books

- E-books in the EPUB format (versions 2 and 3, as Standard Ebooks, Project Gutenberg and most
  shops without copy protection sell them) from a Books folder in Theos storage, USB drives,
  and the Theos stick, which comes with nineteen public-domain books, most of them with their
  pictures so they're fun for children too (new): picture books for small children (The Tale
  of Peter Rabbit, The Tale of Tom Kitten and The Tale of Jemima Puddle-Duck with Beatrix
  Potter's own pictures, The Velveteen Rabbit, The Story of the Three Little Pigs, Johnny
  Crow's Garden, The Real Mother Goose with hundreds of colour pictures, Winnie-the-Pooh with
  E. H. Shepard's drawings, 'Twas the Night before Christmas), classics in their illustrated
  editions (The Wonderful Wizard of Oz with W. W. Denslow's pictures, The Wind in the Willows,
  Treasure Island, A Christmas Carol with John Leech's, The Adventures of Sherlock Holmes,
  The Secret Garden, Anne of Green Gables) and three long novels without pictures (Pride and
  Prejudice, Little Women, The Adventures of Tom Sawyer). The illustrated ones are Project
  Gutenberg's e-books, the others Standard Ebooks' (see `tools/get-demo-books.sh`). Books in
  folders inside Books are found too: `tools/get-demo-books.sh --kids` fetches fifteen
  children's classics for a "Children's books" folder (Alice in Wonderland and Through the
  Looking-Glass with Tenniel's pictures, Peter and Wendy, Winnie-the-Pooh, Beatrix Potter's
  tales, The Jungle Book, Just So Stories, Black Beauty, The Railway Children, Five Children
  and It, A Little Princess, Doctor Dolittle, Pinocchio, Heidi, Ozma of Oz).
- **Picture books** (new): a picture is kept to about two thirds of the page, so the words
  that go with it share the page, as in a printed picture book (Peter Rabbit went from 59
  pages to 34). The shelf shows a book's own first picture where its cover is one Project
  Gutenberg made up (the title on a pattern), and titles without their subtitles. A Project
  Gutenberg book opens the first time where the book itself starts, on a page of its own,
  past the notice about the e-book (still there one page back), and a cover drawn in SVG (as
  most e-books wrap theirs) is shown.
- **Set as a printed book** (new): paragraphs are justified, each paragraph's lines chosen
  all at once so the spaces come out even (Knuth and Plass's method, as TeX sets books), with
  words hyphenated where that helps (TeX's American English patterns: "un-dertaker",
  "ironmon-gery"), and no word's last letters left alone on a paragraph's last line. Bigger
  text, with fewer words to a line, gains most. Reading aloud puts hyphenated words back
  together.
- A shelf of covers with titles and authors, and a bar under each book showing how far
  through it you are.
- Reading a page at a time in Noto Serif, in a column about 70 letters wide: click the right
  of the page, or press the right arrow, Page Down or Space, for the next page; the left side
  or the left arrow goes back. One chapter runs into the next. Contents jumps to a chapter,
  A- and A+ change the size of the text (kept for next time; the page keeps your place), and
  links in the book (notes, the table of contents) work. Headings, italics, centred lines,
  quotes, lists and pictures are shown as the book sets them.
- Each book opens where you left it (Books.txt in Theos storage).
- **Read aloud** reads from the top of the page you're on; the pages turn as it reads, and it
  goes on into the next chapter (see Reading aloud below).

## Encyclopedia

- Wikipedia without the internet: the ZIM files Kiwix makes (library.kiwix.org), from the
  50,000 best-known articles in 300 MB to all of English Wikipedia with pictures in about
  100 GB, and Wiktionary, Project Gutenberg, WikiHow and the rest made the same way. Files
  are found in an Encyclopedia (or Books) folder in Theos storage, on USB drives and on the
  Theos stick; with none, the app says where to get one.
- Type in the box (or just start typing) to find an article by its title; redirects show
  where they lead. Links go to other articles, Back (or Backspace) returns to where you were
  on the page before, and Home shows the file's first page; "Surprise me" opens an article
  picked at random (a good way to learn something new). Pictures, section headings,
  lists and the boxes of facts are shown; references and navigation boxes are left out.
- Big files open as quickly as small ones: the file is read in pieces as needed, with
  Theos's own xz decoder for files made before 2021 and zstd for newer ones. Read aloud reads
  the article from what's on screen, scrolling along. Checked with
  all of English Wikipedia's 6.9 million articles in 14 GB (the "all mini" file: each
  article's introduction) and the 50,000 best-known articles with pictures in 7 GB; on an
  exFAT drive Theos reads only the part of the file it needs, however far in. For children:
  Vikidia (an encyclopedia written for 8 to 13 year olds, 74 MB) and the Simple English
  Wikipedia (short sentences, everyday words, with pictures: 2.9 GB) open the same way.

## Mail

- **Read your email, offline** (new). Theos never goes online by design, so there's no
  inbox to fetch — instead Mail opens the email *files* you bring on a USB stick, the way
  Books opens e-books. Every email program can save mail as a file: in Gmail, Outlook, Apple
  Mail or Thunderbird, save a message (a `.eml` file) or export a whole mailbox (a `.mbox`
  file), and put it on a USB drive or in a folder called Mail in Theos storage.
- The mailbox files show up in a list. Open one to see its messages, newest first (who it's
  from, the subject and the date); open a message to read it: From, To and the date, the
  message itself, and its attachments, each with a **Save** button that copies it into Theos
  storage where it belongs (pictures into Photos, songs into Music, videos into Videos,
  anything else into Documents, each in a "Saved from email" folder). Works with the mouse or the keyboard (arrow keys to move,
  Enter to open, Esc to go back).
- Messages written in any language come out right (headers and text are decoded from UTF-8,
  Latin-1, Windows-1252 and the "encoded-word" form, whether base64 or quoted-printable), as
  do messages made of several parts (a plain-text and an HTML version, plus attachments); an
  HTML-only message is shown as readable text. Nothing is ever sent — Mail only reads the
  files. *Checked (tools/mailtest) against messages saved by Python's email library: plain
  and UTF-8 text, multipart with attachments (every attachment byte for byte), quoted-printable
  Latin-1, HTML-only, and an mbox of several messages; the app's list and reader were checked
  in QEMU.*

## CDs and DVDs

- The CD/DVD drive inside the PC (SATA, or IDE on older machines), or one plugged in by USB
  (as laptops without a drive use): a disc shows up in Files, Photos' Import, Videos and Music
  like a USB drive, a second or so after it goes in, and Eject opens the tray. A notice says what the disc is good for.
- Data discs (ISO 9660 with Joliet's or Rock Ridge's long names), as Windows, Macs and Linux
  burn them, and .iso images written to a USB stick: open the photos, videos, songs and
  documents on them, or copy them into Theos storage.
- DVDs made at home (camcorders, DVD recorders, burning programs): each film plays whole in
  Videos ("Title 1"), though DVD-Video keeps it in 1 GB pieces. Films sold on DVD are nearly
  all copy-protected (CSS), and Theos says so rather than play them.
- Audio CDs: the tracks are songs in Music, named from the disc's CD-Text when it has some.
  "Copy CD to Music" saves the whole CD into Theos storage (Music/<album>) as FLAC: about
  half the size of the CD's own sound, with every sample the same, and with titles, artist,
  album and track numbers. Once copied, the songs are listed once, from your music.
- Discs in the UDF format only (no ISO 9660 beside it): some DVDs, the discs Windows burns
  "like a USB flash drive", and Blu-ray data discs.
- Not yet: Blu-ray films (copy-protected, like DVD films), and writing CDs and DVDs.

## Sound Editor

A song (any file Music plays) as its waveform: drag across it to choose a part, then Cut, Copy,
Paste, Delete or "Keep only this"; Fade in, Fade out, Louder, Quieter (3 dB at a time), "Even
out" (new: brought to the loudness streaming services play songs at, -14 LUFS, measured as
broadcasters measure it, the peaks kept just under full; it says how loud it was) or Silence.
Undo and redo (Ctrl+Z, Ctrl+Y), play from the cursor or just the chosen part, zoom with the
mouse wheel and move around in the overview below. "Save a copy" writes FLAC (lossless) or WAV
into the Music folder in Theos storage; the original is never changed. Open it from the
Applications menu (it lists your songs with their artists and lengths to choose from) or with
"Open in Sound Editor" in Music.

New, for the whole song or the part chosen:
- **Less hiss**: tape hiss, a fan's hum or a room's rush taken out, learnt from the quietest
  moments, the music kept.
- **Remove clicks**: an old record's clicks and crackle found and filled in with what the
  music around them says should be there (says how many).
- **Slower** and **Faster**: a fifth slower or a quarter faster, as high as it was.
- **Higher** and **Lower**: a semitone at a time, as fast as it was.

## Video Editor

A simple Kdenlive-style editor. Photos, phone and camera videos (.mp4, .mov, .avi) and music
(any song the Music app plays: MP3, M4A, FLAC, Ogg, Opus, WAV and the rest) on the left, a
preview with Play/Pause, and a timeline with Video, Titles and two Music tracks. Add, drag to reorder or move, drag the ends to shorten, split at the red line, delete,
undo/redo; crossfade or dip-to-black between clips; slow zoom and pan on photos; titles in the
middle, at the bottom or on black; volume and fades. The project saves itself. "Export video"
makes an MP4 (H.264 picture, FLAC sound, 480p / 720p / 1080p) in the Videos folder, written by
Theos's own encoders.

## Recording Studio (new)

Record the screen, the camera and your voice into a video, laid out the way OBS Studio is
(simplified) and kept on this computer: recordings go into Videos > Recordings as MP4 files
(H.264 picture, FLAC sound) that Videos plays; nothing is ever streamed or sent.

- **Scenes** on the right (to start: Screen, Screen and camera, Camera, Back in a moment): add,
  remove, rename, and switch between them while recording, with a short fade.
- **What's in a scene**: the whole screen, one window (as the screen shows it), the camera
  (mirrored or not, square or round), a title (its words, three sizes, six colours) and plain
  colours. Each can be hidden, moved up or down, and moved and sized in the preview by
  dragging it or its corner (edges snap; the screen and camera keep their shape); "Fill" and
  "Corner" put it full size or in the bottom-right corner.
- **The preview** shows the scene as it will be recorded, ten times a second.
- **Sound**: the microphone (Automatic or the one you pick) and everything the computer plays,
  each with a level meter, a volume slider (to 200%) and a mute button. The computer's sound
  is taken as one unbroken stream, lined up with the picture by when it's heard (not when an
  app handed it over, up to a third of a second earlier). "Background noise: Quietened"
  fades the microphone out between words.
- **The pointer and clicks** are drawn into the recording (a ring where you click), or not.
- **Settings**: size (as the screen, 1280 x 720 or 1920 x 1080), quality (smaller file,
  balanced, best), 30, 24 or 15 pictures a second.
- Recording goes on with the window minimized, or closed (it only goes out of the way).
  **Ctrl+Alt+R** (or Windows+Alt+R) starts and stops it from anywhere, even with the studio
  closed; **Ctrl+Alt+P** pauses. While it records, the studio's dock icon has a red dot.
- The pictures are made and coded alongside the desktop (the studio is a program of its own
  on Theos's app engine, which runs it on a core of its own), so the desktop doesn't wait: the
  picture is cut into bands of rows, one per core, each its own slice, and a block of the
  screen that hasn't changed since the last picture is skipped without being converted (a
  still desktop costs 4.7 ms a picture at 1600 x 900 on a Raspberry Pi 4's four cores, a whole
  screen changing 45 ms; the Video Editor's encoder took 97 ms for a still picture). When the
  coder falls behind, the pictures it missed are sent as "the same again", so the video keeps
  time with the sound.
- **Only what changed is worked on**: the studio takes only the tiles of the screen that
  changed (from the desktop's own change map, not a copy of the screen), draws only those
  parts of the picture again, and the coder looks only at those blocks. In QEMU on the Pi
  (four cores, 1024 x 768, 30 a second, the preview showing) 15 seconds took 10 ms a picture
  where it took 33 ms before, 41 KB of the screen a picture instead of 3 MB; 452 of the 456
  pictures were coded (4 sent again, 73 before), and the file plays in ffmpeg whole.
- A recording is kept in memory and saved when it stops, a piece at a time so the desktop
  keeps going. One that reaches 2 GB is saved as a part and the next part begins by itself.

## Games

A folder in the Applications menu. Best times, wins and the pinball high score are saved;
little sound effects play through the sound card. Cards move by dragging or with a single
click.

All six games are drawn in three dimensions now (new), by Theos's own 3D graphics core. In
the pinball, the card games, Mines and Sudoku that means solid things on a table under a lamp, seen from where the
player sits, with shadows; and what's thrown about in them (the tiles a mine blows off the
board, the cards when a game is won) tumbles and lands as solid things do, moved by Theos's
own physics engine. The rules and the keys are as they were. A board at rest has its edges
smoothed (the picture is drawn four times a fraction of a pixel apart and averaged).

- **Neon Grill Pinball**: an original 1980s-diner table. A 3D opening shows the whole machine
  lighting up in a dark arcade before the camera swoops down onto the playfield; shaded burger,
  donut and pie bumpers, E-A-T lanes, M-E-N-U drop targets, a fries spinner, a see-through
  milkshake ramp, the kitchen window, glowing lamps, food orders to fill and serve, a two-ball
  lunch rush, a dot-matrix score display and a ball saver. Flippers on Shift or by clicking
  either half of the table. The table's artwork is painted on another core while "Setting up
  the table" shows, so the pointer and everything else stay lively meanwhile. The ball, the
  flippers and everything it hits are now bodies in Theos's own physics engine (new), the
  one the Experiments and the 3D Editor use. And the table is now a machine in three
  dimensions (new), seen from where the player stands: a cabinet with a red and white
  checkered trim and a chrome bar at the front, the playfield's artwork lying flat with its
  lamps lighting up on it, and standing on it chrome rails and posts (made from the very
  walls the ball bounces off), bumpers with their dishes on top, drop targets that sink
  into the table, the slingshots, flippers that swing, the spinner, a chrome ball with its
  shadow, and the milkshake ramp in see-through pink plastic with the ball climbing it.
  New: the whole machine is now physical in three dimensions, on the 3D physics engine. The
  ball is a steel ball rolling on a playfield that leans towards you, under glass: it skids
  when it's struck and then rolls, and takes spin off the rubbers and the flippers. The
  milkshake ramp is a real ramp, slab by slab: a strong shot climbs it, goes round the
  hairpin and drops off the lip into the right inlane; a weak one slows, stops and rolls
  back down. The fries spinner is a plate on an axle that the ball sets spinning (a turn
  over the top counts), the gate at the top of the plunger lane is a flap on hinges that
  swings open for a ball going up and shuts against one coming down, the drop targets sink
  into the table when hit, and the plunger strikes the ball, harder the further it's pulled
  (a gentle pull drops it into the E-A-T lanes, a full one sends it round the orbit). Nudge
  the table with N or the Up arrow (it jolts the balls, and three nudges in two seconds
  bring a tilt warning). The backbox stands behind the playfield with the dot-matrix score
  in it, and V (or the View button) shows the whole machine from further back, three
  quarters on: legs, cabinet and backbox.
- **Starbase Breach**: an original first-person shooter: three station decks with keycard
  doors, secret walls, three weapons, four kinds of robots and the Warden; easy/normal/hard;
  automap; decks unlock as you clear them. The decks are now built in three dimensions
  (new) and drawn by Theos's 3D graphics core instead of ray cast in columns: every wall,
  floor and ceiling panel a textured surface, doors that slide into the wall, and the
  robots, pick-ups, barrels and lamps put together from solid shapes (a drone is a ball
  with a ring and a red eye; a Hulk walks on two legs) and lit by the lamp you carry. A
  robot destroyed flies apart, its pieces tumbling across the floor (Theos's own physics
  engine) and lying where they land. The picture is half the window's size each way,
  doubled (it was a third or less). Doors open by themselves for whoever walks up to
  them (new; Space or E still opens them, and a keycard door without its card says which
  card it wants), stay open while you or a robot are in the doorway or within a square of
  it, and shut a second and a half after the last one has gone: a door never shuts in
  your face or at your heels, so none can keep you from going on or going back.
- **Solitaire** (draw 1 or 3) and **FreeCell**: the cards are thin solid cards on a felt
  table (new), a pile as thick as the cards in it. A new game is dealt out from the stock,
  card after card; a card goes to its place in an arc and turns over about its long edge;
  one that's dragged is lifted off the table, its shadow showing how high. Win, and the
  cards are thrown up from their piles and come tumbling down in a heap.
- **Mines** (easy, medium, hard; right-click or "Flag" for flags): a board of raised tiles
  (new). A tile uncovered sinks into the board, and those an empty square uncovers with it
  follow in a ripple; a flag is a little pennant stood on its tile; and a mine going off
  throws the tiles round it into the air, which tumble and land on the board and the table.
- **Sudoku** (puzzles made on the spot, always with one answer; notes): a wooden board (new)
  with the numbers as tiles standing on it, the puzzle's own dark, yours light, one that
  clashes red. A number put in drops onto its square; the chosen square's tile is lifted;
  notes are written on the board; and when it's solved a wave runs through the tiles.

## Calendar, Clock, Contacts, Notes, Paint and Calculator

- **Calendar**: month view with today marked, holidays, and events (times, every
  week/month/year for birthdays) kept in Theos storage; today's appear under the desktop clock,
  and clicking the dock clock opens the Calendar. Birthdays from Contacts show on their day.
  With a town chosen (Settings > Date & time), the new and full moons and the quarters show on
  their days, and the day picked shows its sunrise, sunset and moon ("Waning crescent, 2%
  lit"), worked out offline (within a minute of the almanac's times). **Holidays for your
  country** (new): the town chosen gives its country's public holidays and the days most
  people mark (the US, Canada, Mexico, the UK, Ireland, France, Germany, the Netherlands,
  Spain, Italy, Portugal, Sweden, Finland, Poland, Greece, Australia and New Zealand): Victoria
  Day, the UK's bank holidays and the day off when Christmas falls at a weekend, King's Day,
  Midsummer Eve, Orthodox Easter in Greece, Mothering Sunday. With no town chosen, the US's.
- **Clock**: the time in big numbers and three tabs. **Alarms**: a time (big hours and
  minutes with arrows above and below, minutes in fives, AM/PM), a name ("Pills"),
  just once, every day, weekdays or weekends, each with an on/off switch; an alarm rings with
  the reminder notice and a chime (again every few seconds, for up to five minutes, until OK or
  "In 10 minutes"), even with the Clock closed; one set for just once switches itself off.
  **Timer**: 1, 3, 5, 10, 15, 30 or 60 minutes with one click, or a minute more or less; start,
  pause, reset; a ring empties as it counts down, and it rings the same way when it's done (its
  time shows on its tab while you look at the others). **Stopwatch**: start, stop, laps, reset.
  Space starts and stops. Alarms are kept in Theos storage ("Clock.txt"). With a town chosen,
  today's sunrise, sunset and moon show beside the time.
- **Contacts**: an address book. Everyone in alphabetical order with round initials; type to
  find someone (by name, phone or email). Mobile and home phones, email, address, birthday
  (typed any common way, "June 4, 1945" or "6/4"; shown with the age they turn) and notes; add,
  change, delete (asked first). Birthdays show in the Calendar and under the desktop clock on
  the day. Kept as "Contacts.vcf", a vCard file: the format phones and email programs use.
- **Notes**: quick notes and lists, like sticky notes: the list on the left (pinned notes
  first, then the newest, with each note's first line and when it was changed) under a box
  that searches the notes by anything written in them; the note on the right in one of six
  colours, word wrap, New note, Pin (keeps a note at the top), Checklist (the line gets a box
  to tick: click it and the line is ticked, greyed and struck through; Enter starts the next
  item), Delete (asked first, unless it's empty), Read aloud. Notes save themselves a moment
  after you stop typing ("Notes.txt" in Theos storage).
- **Undo for what you delete**: a note, a person in Contacts, a calendar event or an alarm
  that's just been deleted can be brought back with the Undo button on the notice that says
  so, for ten seconds (as files sent to the Recycle bin can).
- **Camera** (new): the picture from a USB webcam or a laptop's built-in camera (USB Video
  Class: Motion-JPEG or uncompressed pictures, on USB 3 ports, and on USB 2 for high-speed
  cameras, as the ones built into laptops from about 2010 to 2014 are), like a mirror or not; Take
  photo (Space or Enter), at once or after a 3-second countdown, into Photos, in a "Camera"
  folder.
- **Screenshots**: Print Screen saves a picture of the whole desktop, Alt+Print Screen of the
  window in front, as a PNG in Photos, in a "Screenshots" folder ("Screenshot 2026-12-02
  06.05.51.png"), with a notice saying where; handy when asking someone for help. (USB and
  PS/2 keyboards; the pointer isn't in the picture.)
- **Applications menu**: every app with its full name under its icon (long names on two
  lines). The icons are rounded tiles with a gentle gradient, each in its own colour (no two
  side by side alike) with its own picture: Settings is a gear, the Games and Documents folders
  show the apps inside them. The line along the bottom says what the app the pointer (or the
  arrow keys) is on is for ("Contacts: Names, phone numbers, addresses and birthdays").
  **Type to find an app**: just start typing while the menu is open; it finds apps by name or
  by what they're for or known as ("word" finds Writer, "excel" Spreadsheets, "alarm" Clock,
  "wikipedia" the Encyclopedia), apps inside the folders too; Backspace takes letters away, Esc
  shows everything again, Enter opens the first. **It finds your things too**: under the apps
  found, "Your things" lists the documents, photos, songs, videos and books in Theos storage
  whose names have the words (songs by title, artist and album as well), the people in
  Contacts (by name, number or address), your notes (by anything written in them), and an
  offer to look the words up in the Encyclopedia. The arrow keys go down into the list; Enter
  or a click opens the thing in its app: the photo in Photos, the song playing in Music, the
  person in Contacts. **A slip of the fingers is forgiven** (new): "calender" finds the
  Calendar, "exel" Spreadsheets, "wrighter" Writer, "fotos" Photos and "Jonh" John (a letter
  missing, added, changed, or two swapped; none in words of three letters or fewer, where a
  slip makes another word), after everything found as typed; the same in Contacts', Notes',
  Music's and Photos' own search boxes. The everyday apps sit together (Calendar,
  Clock, Contacts, Notes, Calculator); the menu uses six columns on small screens so
  everything still fits.
- **Reminders**: each event can remind you at its time (all-day events: that morning), 15
  minutes or an hour before, or the day before. A reminder chimes and stays on screen until
  you press OK (or "In 10 minutes" to be reminded again); one that came due while the computer
  was off shows when it starts, up to an hour late.
- **Daylight saving time**: the clock moves forward in March and back in November by itself
  (US rules), also when the computer was off at the time; it can be turned off in Settings >
  Date & time.
- **Paint**: a drawing program like MS Paint with a clean Mac-style look: pencil, brush (new:
  a smooth curve through where the mouse went, with soft edges, instead of a chain of dots), spray,
  eraser, fill, colour picker, text, lines, rectangles, rounded rectangles and ellipses
  (outline, filled or both), stamps (a star, a heart, a flower, a sun, a smiley and a paw
  print, in any colour and six sizes; drag for a trail of them), select and move, copy/cut/paste, crop, rotate, flip, resize, zoom,
  undo/redo; opens every photo type above, saves PNG and JPEG, and prints.
- **Calculator**: big buttons, x and / before + and -, percent, square root, squares, 1/x, a
  history of sums, and the keyboard.
- **3D Viewer** (new): turn a solid thing round and look at it. A cube, a ball and a ring
  are built in; models in Theos storage are listed beside them: STL files (what 3D printers
  take, text or binary) and Wavefront OBJ files. Drag to turn, the wheel to come nearer, six
  colours, a checkered pattern, turning by itself. It is drawn by Theos's own 3D graphics
  core, which follows Vulkan's rules pixel for pixel and uses every processor core (no
  graphics driver needed); the line under the picture says how long each one took. See
  [3d-graphics.md](3d-graphics.md) for what that core is and isn't. Edit hands the model to
  the 3D Editor. **Ray traced** (new) shows the model as a photograph would: standing on a
  floor under a sky with a sun, as plastic, metal, glass or something matt, with soft
  shadows, reflections and light bouncing between things, worked out by following light's
  paths (what graphics cards call ray tracing, done here by the processor's cores). A clean
  small picture comes at once; left alone it's refined for as long as it takes (the line
  on it counts the samples), and turning the model starts it again. A still model's edges
  are smoothed in the ordinary view too. Lamps (glowing things) light the rest cleanly now:
  rays are aimed at them (new). **Big models** (new): one of over 100,000 triangles turns
  as a copy in 50,000 with the shape kept (quadric error metrics), and the whole of it shows
  when it stops; the line under the picture says both.
- **3D Editor** (new): make and change 3D models the way Blender does, so the same habits
  work in both. Add a plane, cube, ball, cylinder, cone or ring; click to choose (Shift
  adds), drag the Move, Rotate and Scale handles, or press G, R or S, then X, Y or Z for one
  direction and a number for an exact amount; Shift+D copies, X deletes, H hides. Tab
  edits a thing's points: click a point or a face, B for a box, A for all; move, turn and
  resize them, E pulls faces out (extrude), and the side panel subdivides, merges, flips and
  deletes. The view turns by dragging empty space (or with the middle button), moves with
  Shift+drag, zooms with the wheel, and looks from the front, side or top with the axis
  balls or the number pad (5: flat, orthographic). The side panel lists the scene (the eye
  hides a thing) and the chosen thing's name, place, turning and size (drag a number or
  click to type one), its colour, smooth or flat faces, and what it's made of (new: matt,
  plastic, metal, mirror, glass, or a lamp that lights the others), and **Simplify** (new):
  half the triangles with the shape kept, for big imported models (it says how many there
  are; Undo goes back). Solid and wireframe
  views, and **Rendered** (new, as Blender's is): the scene ray traced under a sky, on a
  floor, refined while nothing is touched, with all the editing still working; Save
  picture puts what it shows into Photos. A view left alone has its edges and lines
  smoothed. Undo and redo (48 steps). Open brings in OBJ and STL files from Theos storage; Save writes
  the scene to Models/ as OBJ (Blender and nearly every 3D program open it, with names,
  colours and what each thing is made of), 3D print as STL. **Drop** (new, above the view):
  let go of things and they fall, tumble, knock into each other and come to rest as solid
  things do (Theos's own physics engine, in three dimensions). What's chosen falls and the
  rest stands still for it to land on; with nothing chosen everything falls. The ground is
  the grid (or under the lowest thing, if that's lower). A ball rolls, a box lands flat or
  tips off an edge, a cylinder stands on its end or rolls on its side; each thing counts
  as the shape its points enclose (a ring's hole counts as filled). Drop again stops them
  where they are, and Undo puts everything back. *Waiting for a try on a real PC* (QEMU shows it working).

## Experiments (new)

Things made of mathematics to watch and play with, in the Drawing & 3D folder. Chosen from
the list down the left; each has its own buttons along the top. New: each is a little world
in 3D, drawn by Theos's own 3D graphics core (the one the 3D Viewer and the games use), lit
by a lamp, with shadows on the floor, and the pointer's line of sight followed into it, so
you grab, stir and pour things where they are:

- **Ink**: drag the pointer to stir ink into water in a white dish on a table. The water
  flows as water does (it can't be squeezed, so a push curls into a pair of whirls and jets
  bloom like mushrooms), and seven inks mix as real ink does on paper: each takes its share
  of red, green and blue light away, so blue over yellow comes out green. "In the dark"
  makes it glowing dye in a black dish in a dark room; "Stirs by itself" squirts ink in now
  and then when you're not; Clear starts over.
- **Pond**: a garden pond with stones round it and pebbles on its floor, seen from its
  side. Click to drop a pebble in (its splash throws up drops that make rings of their own
  where they land), draw a finger through the water, or turn on Rain, which falls drop by
  drop. The rings travel as real ones do: long waves outrun short ones, so a splash spreads
  into a train of rings with the wide ones leading, and they come back off the pond's
  edges. The water is drawn by following the light at every point of it: it mirrors the sky
  as much as Fresnel's equations say for the angle you look at it (little looking down,
  more towards the far side), the sun glints on the sides of the waves tipped just right,
  the pebbles wobble as the light bends through the waves, the water takes the red out of
  the light the further it goes, and the bright net that dances on a pool's floor is there
  (the waves' crests gather sunlight like lenses). Calm stills it.
- **A pool** (new, in place of "Pouring water" and "Waves in a tank"): a tiled pool set
  into a stone terrace, with rubber ducks and a beach ball floating on it, seen from above
  at an angle (drag outside the water to walk round it). Click the water to drop a pebble
  in and watch the rings spread and come back off the walls; drag through it to send waves
  across; pick up a duck or the ball and put it down somewhere else. Pour tips a jug over
  the edge and fills the pool (until it's full); Rain falls drop by drop under a grey sky;
  Waves starts a paddle at the far end, sending regular waves the length of the pool to
  meet the ones coming back; Slosh jolts the basin so the water surges to one end and back;
  Ball drops another beach ball in with a splash; Light goes through day, evening (the low
  sun leaving half the pool in the walls' shadow) and night (lamps under the water lighting
  it from below). The water is worked out across its whole surface (128 by 72 columns,
  under real gravity: the pool sloshes end to end in 2.28 seconds, as 2L/√(g·depth) says),
  and drawn by following the light at every point of it: the tiles and the dark line along
  the floor seen through it, bent by every ripple, the sky and the walls mirrored at the
  angle you look at it, the sun's glint, and the bright lines that wander over a pool's
  floor (the sunlight bent through each little patch of the surface and followed down to
  where it lands). The toys float at the water's level, lean with its waves, drift with it
  and push it aside as they go.
- **A beach** (new): sand sloping up out of the sea and waves rolling in, seen standing on
  the beach, to show two ways of doing a sea and how the light changes it. "Water: swell"
  is the open sea as most games draw it, waves of several lengths added up: quick and
  lively, but it doesn't know the beach is there, so the waves don't slow or break and at
  the sand's edge the water only rises and falls. "Water: surf" is the same columns of
  depth and flow worked out along a line (the shallow-water equations), forty strips of them across the shore over the
  beach's own floor: the waves slow as the water shallows, crowd together, steepen and
  break into foam (first on a sandbar offshore), then run up the sand and drain back,
  leaving it darker where it's wet. "Light" goes through morning, noon, sunset and night,
  under the moon and stars; the water follows the light as the pond's does: the sky
  mirrored more the further off you look, the sun's (or the moon's) glitter in a path
  across the waves, the sand seen through the shallows as turquoise and deep water blue.
  Drag to look along the beach. (The drops aren't a third choice: a beach's worth of sea
  as drops would be millions of them.)
- **Cloth, rope, jelly**: a flag on a pole in a garden, the wind pressing on every bit of
  it as on a sail, so it flaps and streams out as a real one does, to grab and pull about
  (with "Tears" on, pull hard and it rips); ropes with weights hanging from a beam, started
  off every way so they swing round as well as to and fro; blocks of jelly dropped on a
  table and a wooden slope, solid all through, that keep their volume (they bulge as they
  squash) and grip what they land on, to throw about. All particles and links, the same
  mathematics as the water.
- **Spots and stripes**: animals' coats growing by themselves on a ball that turns slowly on
  a stand, from a few drops of two chemicals that spread and react, as Alan Turing guessed
  they do: a leopard's spots, a zebra's stripes, coral, a maze and a giraffe's patches, each
  from two numbers alone. The spreading is the ball's own, so the pattern closes round it
  with no seam and the spots stay round. Paint on the ball to start more.
- **Mandelbrot set**: as a landscape, a model of it on a slab seen from above at a slant:
  each point's height is how long it took to escape, the set itself a dark plateau on top,
  its filaments ridges in the light. Click on it to go in twice as close there, or "Zoom by
  itself" for a dive ten trillion times closer into Seahorse Valley and back out.
- **Planets**: in space, among the stars, the view turning slowly round: the Sun with
  Mercury, Venus, the Earth, Mars and a comet, each orbit tipped as the real one is (the
  comet's steeply, its tail streaming away from the Sun); three suns chasing round a figure
  of eight; two suns with a planet going round both. Each planet is a globe lit from its
  sun's side, so you see its night side too. Drag on the plane to throw in a planet of your
  own. Their energy is kept to within a few parts in ten million, so orbits stay orbits.
- **Falling sand**: a sandbox of over 450,000 little cubes. Hold the pointer down to pour
  sand or water where you point; sand piles up in cones as steep as sand stands, water soaks
  into sand (wet sand is darker and stands twice as steep, as a sandcastle does) and then
  runs and fills hollows; Stone builds, Dig takes away. What goes over the sides falls out.
  Sand pours in by itself until you turn it off.
- **Blocks and balls** (on Theos's own physics engine, in 3D: solid bodies): a tower of
  wooden blocks laid crosswise, three to a layer, to pull apart or knock down with a ball, a
  pyramid of 55 cubes, a curving row of dominoes, a bridge of planks hinged together at both
  sides that sags under falling crates, Newton's cradle with its balls hung on V strings, and
  a shower of solids (balls, boxes, stones, cans and pyramids). Pick anything up, carry it
  and throw it; a click on the floor drops a new one there. Things slide, tip, stack, bounce
  and come to rest as they would (the engine's laws are checked by `tools/mathtest`).
- The line at the bottom says how big the sum is and how long it takes on this computer.
  What the mathematics is, for the curious: [development.md](development.md#the-mathematics-core).
- Kids mode can show it (Settings > Kids), and it's on for a new child's desktop.

## Storage, files and backup

- **Storage**: a "Theos Library" partition on the Theos USB stick itself or in free space
  on an internal NVMe/SATA disk. Windows and other partitions are never touched.
- **Internal disks** in every mode a SATA controller can be set to in the firmware: AHCI,
  "RAID On" (Intel Rapid Storage and AMD RAID, which many laptops ship with) and the older
  "ATA"/"IDE" mode (with DMA where the controller has it), as well as NVMe, including NVMe
  drives hidden behind Intel VMD (Rapid Storage's "VMD" setting, on by default on most laptops
  with an 11th-generation Core or newer; *waiting for a try*). CD/DVD drives are skipped.
- **RAID volumes** (several disks acting as one) are put back together and shown as one disk:
  Intel Rapid Storage's RAID 0, 1, 5 and 10, two volumes on the same disks too, on SATA or
  NVMe drives, and Linux's software RAID (linear, RAID 0, 1, 4, 5, 6 and 10). A volume with a
  disk missing still reads from the copy or the parity that's left, and Disks shows each of
  its disks, which one is missing, and a warning. Theos storage can be set up on a healthy
  Intel RAID 0, 1 or 10 volume (marked "dirty" while it's being written, as Rapid Storage
  does, so it's checked after a power cut); other volumes are only read. *Checked against
  arrays made by Linux's mdadm; waiting for a try on a real PC.*
- **Files**: browse Theos storage and USB drives; new folder, rename, move; Delete goes to a
  Recycle bin (restore, delete forever, empty), and the notice that says so has a big Undo
  button for ten seconds that puts it straight back; copy folders and files from USB drives
  into Theos and from Theos onto USB drives and cards (FAT, exFAT, and Linux and Mac drives).
  Each file shows when it was last changed and its
  size, with an icon for what it is (photo, song, video, Word, Excel, PDF, e-book).
- **ZIP files** (new): Files unpacks them and makes them. Pick a ZIP in Theos storage and
  press Unpack (or double-click it): its files go into a new folder beside it, named after
  it, folders inside it and all. A ZIP on a USB drive, a card or a disc unpacks into a
  folder of Theos storage you choose; the drive isn't written. Pick any file or folder and
  press Make ZIP for an archive beside it ("Trip.zip"); what's packed already (photos, songs,
  films) goes in as it is, the rest is packed smaller. Both show a notice while they work
  and say at the end how many files there were. Careful with what an archive can do: a
  name inside it that points out of its folder ("..", a drive letter) is left out, a
  member that isn't what its check sum says is left out and counted, files locked with a
  password are left out and counted (Theos can't unlock those), and it won't start if
  Theos storage hasn't room for everything unpacked. Names with accents come out right,
  from new ZIPs (UTF-8) and old ones (the DOS character set). Limits: a single file inside
  a ZIP, and a ZIP being made, must fit in a third of the memory that's free (1 GiB at
  most); archives Theos makes hold up to 65,535 files and 4 GiB. *Checked against archives
  made by Python's zipfile (packed and stored members, an empty folder, 66,000 members,
  written to a pipe, a comment at the end) and the other way round with Python and `unzip
  -t`; in the emulator the unpacked files were read back off the disk and compared.*
  The toolbar now takes a second row in a narrow window (Delete used to be cut off).
- **Disks**: every disk inside the PC and plugged in, with its partitions, sizes and free
  space; set up Theos storage; a storage health check with a safe repair; erase and format a
  USB drive (never an internal disk or the Theos stick); find deleted photos on a card or
  USB stick; check that a USB stick or card is really as big as it says.
- **Backup**: one button copies everything in Theos storage to a USB drive, into a "Theos
  Backup" folder that opens on any computer. Only new and changed files are copied; changed
  files are added beside the old copy with the date in the name, so older versions stay.
  Every copy is read back and checked, and nothing already on the drive is changed or deleted.
  Restore copies a chosen backup back into Theos without replacing anything (a changed file
  comes back as "Name (restored)"). The desktop reminds you when the last backup is over 30
  days old, and when a backup drive is plugged in. The drive can be one formatted on Windows
  (FAT or exFAT), Linux or a Mac (new; not Windows' NTFS, which Theos only reads). While it
  copies it says about how long is left (new: from its speed over the last 20 seconds or so,
  so a big video or a folder of small files doesn't throw it).

## Bluetooth

- Bluetooth keyboards and mice (classic Bluetooth) through the laptop's adapter or a USB
  dongle: Settings > Bluetooth searches, pairs (showing the number to type on a keyboard) and
  remembers them (Bluetooth.txt in Theos storage); they reconnect by themselves when switched
  on. Remove forgets one.
- **Bluetooth Low Energy** keyboards and mice (new: many newer ones are only that): found by
  the same search, paired (a mouse at once, a keyboard by typing the number shown), and they
  reconnect by themselves when switched on.
- **Adapters that need firmware first** (new): Intel's (8260, 8265, 9260, 9560, AX200, AX201,
  AX210, AX211) and Realtek's (RTL8723, 8761, 8821, 8822, 8852) get their firmware from the
  Theos stick's "firmware" folder (from linux-firmware) when Theos starts.
- Not yet: Bluetooth sound devices. Settings says when an adapter can't start.

## USB, phones and printers

- **USB**: every kind of USB controller: USB 3 (xHCI), USB 2 (EHCI) and USB 1 (UHCI on Intel
  and VIA chipsets, OHCI on AMD, NVIDIA and others, also as the companions that take a USB 2
  port's slow devices). USB drives, card readers with one slot or several (FAT12/16/32, exFAT,
  NTFS, ext4, HFS+, BitLocker), hubs, printers,
  phones, keyboards and mice on any port; USB sound devices on USB 3 ports.
- **Bluetooth headphones and speakers** (new, not yet tried on real ones): pair them in
  Settings > Bluetooth like a keyboard or mouse (no number to type), and sound plays through
  them: they appear in Settings > Sound and are chosen by themselves when they connect, as a
  USB headset is. Known ones reconnect when switched on. Their own play and volume buttons
  and their microphones don't work yet.
- **Cooler, longer on battery** (new): on Intel processors, cores with nothing to do go
  into their deep sleep states (their power cut, not just paused), which is where most of
  an idle laptop's power went. Theos tries it carefully the first time and remembers
  whether it worked.
- **The processor's speed follows the work** (new; on a Latitude E6530 the boost now comes in,
  3.5 GHz where it ran at 2.7; the others not yet tried on a real PC): until
  now the processor ran at whatever one speed the firmware started it at. Now it slows down
  when there's little to do and uses its boost when there's a lot: on Intel processors from
  2015 on and AMD ones from 2020 on the processor picks for itself once Theos switches that
  on; on older ones (a 2012 laptop's among them) Theos picks, a hundred times a second, and a
  key or a click asks for full speed at once. On the battery it leans towards saving.
  Settings > This PC says which.
- **More by the graphics chip** (new; Intel Ivy Bridge; on a Latitude E6530 the render
  engine's start-up tests pass and the overlay plane showed a film, with the desktop redrawn
  a sixth as often and about 2 W less drawn; the enlarged desktop and the 3D Viewer are
  still to be seen there):
  its render engine puts the desktop on the screen when it's shown enlarged (bigger text, a
  lower resolution) and draws the 3D Viewer's models; videos go on the display's overlay
  plane, which converts and enlarges them itself while the desktop's controls and menus
  stay on top. Each only after a test at start-up; otherwise everything is as before.
  Settings > Display has a line, "The graphics chip", that says what it's doing for Theos
  right now (new): putting the desktop on the screen, decoding H.264 videos, enlarging the
  desktop, drawing 3D models, showing videos on its overlay plane. If a part ever stops
  answering, it drops out of that line and Theos does that work itself again.
- **The timer no longer ticks when nothing happens** (new): Theos used to be woken a hundred
  times a second to look whether anything needed doing. Now, when the desktop is quiet, it
  sets its timer for when it next needs to look (a tenth of a second ahead, a quarter with the
  screen asleep) and sleeps till then; a key or the touchpad still wakes it at once. In the
  test emulator: 775 wake-ups a minute instead of 6,000 with a PC's own keyboard, about 2,000
  with a USB keyboard and mouse (which have to be asked for their news 33 times a second).
  On a Latitude E6530 left alone for four minutes (Wi-Fi joined, a USB mouse): 2,123
  wake-ups a minute, the first core in its deepest sleep 96% of the time, the whole
  processor drawing 5.1 W.
- **Disk health** (new): the disks inside the computer keep their own health reports, and
  Theos reads them: Disks shows each one's health, temperature, hours of use and (for SSDs)
  how much of its life is used. A disk that says it is failing, or has places it can no
  longer read, gets a clear notice a little after start, with the advice to open Backup.
- **Windows drives** (new): drives and partitions in Windows' own format (NTFS) can be read:
  an external drive made for Windows, or the Windows disk inside the PC, shows up in Files,
  Import and the apps like any other drive, with its photos, music and documents. Theos never
  writes to one (so it isn't offered for backups or "Copy to USB"). Files that Windows
  compressed are unpacked as they're read; Windows' own system folders and encrypted files
  aren't shown. Older disks' logical drives (D:, E: inside an "extended" partition) are found
  too. Disks shows how much of a Windows drive is free (counted from the drive's own map of
  its space: the same figure Linux gives).
- **Linux and Mac drives** (new): drives formatted on Linux (ext2, ext3 and ext4: Linux PCs'
  disks, and a home NAS's disks moved to the PC) and on a Mac (HFS+, "Mac OS Extended": Macs
  from 1998 to 2017, external drives, and Time Machine backup drives, whose backed-up folders
  show their files) are read like any other drive, also the Mac's older partition map and
  Mac OS 9's wrapped volumes. Hidden files (names starting with a dot) aren't shown.
  **Copies can be added to them** (new): Files' "Copy to USB" and Backup add files and folders
  to a Linux or Mac USB drive the way they do to any other; as everywhere, nothing that's on
  the drive is changed or deleted. Names keep their accents and any language (stored the way
  a Mac stores them), new files belong to whoever owns the drive's folders, and a big folder
  (thousands of files) takes more as Linux's own index would. Theos writes only to a drive
  that was put away properly (Linux's "clean", a Mac's journal empty) and marks it "in use"
  while it writes, so if the power goes out part way, Linux or the Mac checks it before using
  it. Not written to: a drive left in use or locked, Linux drives using quotas and alike, and
  Mac OS 9 volumes. *Checked with Linux's and Apple's own checkers (e2fsck, fsck_hfs) after
  copying 1,514 files to each kind, and with Linux reading every file back; waiting for a try
  with a real Mac or NAS drive.*
- **BitLocker** (new): a drive or partition Windows encrypted with BitLocker (many Windows 11
  PCs' own disks, "BitLocker To Go" USB sticks) shows up as a locked drive. Opening it asks
  for its 48-digit recovery key or its password, and says where the recovery key is (the
  Microsoft account at aka.ms/myrecoverykey, or the printout or USB stick saved when it was
  turned on), with the key's ID to find the right one. On a processor with AES instructions
  (Intel since 2010, AMD since 2011) the drive is decrypted by them (new), several blocks at
  once; elsewhere by tables, as before. A startup key file (.BEK) on another
  USB drive opens it by itself, and so does a drive whose protection is suspended. Then it's
  read like any NTFS or FAT drive; nothing is ever written. Every kind Windows has made since
  Vista: XTS-AES, AES-CBC and the old "diffuser". A PC's own disk that Windows opens with its
  security chip (TPM) needs the recovery key too, and Theos says so: the chip opens the drive
  only for that PC's own Windows, started its usual way. That's what keeps a stolen laptop's
  files safe, so no other system can use it (Linux can't either). *Checked against the
  volumes Linux's cryptsetup is tested with, made on Windows.*
- **Card readers** (new): a USB card reader with several slots (SD, CompactFlash, Memory
  Stick...) shows each card as a drive of its own, and a card put in or taken out while
  Theos runs appears or goes away within a couple of seconds. Files can add copies to a card
  in a card reader (Theos now waits as long as Linux does for a card to finish writing, where
  before it gave up after two seconds).
- **Find deleted photos** (new): Disks' "Find deleted photos" looks on a camera's card or a
  USB stick for photos and videos that were deleted, or were left behind when the card was
  formatted, and copies what it finds into Photos ("2026-12-04 Recovered from ..."). Deleted
  files come back with their names (FAT loses the first letter of a short name) when nothing
  has been written over them, also when a file was stored in pieces scattered over the card
  (as on a nearly full card). On a formatted card the photos and videos (JPEG, PNG, HEIC, MP4,
  MOV, AVI) and cameras' raw photos (Canon CR2 and CR3, Nikon NEF, Sony ARW, Olympus ORF,
  Panasonic RW2, Fuji RAF, Pentax PEF, Adobe DNG) are found by searching. On a **Windows drive
  (NTFS)** (new) a deleted photo comes back by its full name from the drive's file table, as
  long as its space hasn't been written over since — the way Windows' own recovery programs
  do it; and the drive's empty space is then searched like a card's, which finds photos whose
  place in the file table has been taken by newer files. The drive is only ever read. *Checked on FAT16, FAT32 and exFAT cards and NTFS drives
  made by Linux, with deleted files (photos, videos and all nine raw kinds), files in up to
  five pieces, and formatted cards: every file came back byte for byte; files not deleted, and
  deleted files written over since, are left alone.*
- **Check real size** (new): Disks' "Check real size" tells a genuine USB stick or memory
  card from a fake one: the kind sold as 256 GB that really holds 8, and silently loses
  whatever is saved past that. Instead of filling the drive for hours, Theos writes small test
  marks in a few hundred places spread over the drive's **empty space**, reads them back, and
  puts back what was there: about a minute, the files on the drive aren't touched, and the
  drive ends up exactly as it was. It finds drives that throw away what's written past their
  real end and drives that wrap round and write over their own beginning, says how much is
  really there, and offers to **set the drive up at its real size**, so it keeps what's
  saved on it from then on. A worn drive that loses marks here and there, and a write-protected
  card, are told apart from a fake. Nothing else can write to the drive while it's checked, and
  turning the computer off part-way puts everything back first. For FAT and exFAT drives (what
  sticks and cards come as; others can be erased first). *Checked with thirty pretend drives
  (genuine; fakes that lose or wrap round, with and without a memory of recent writes; worn;
  write-protected; FAT16, FAT32 and exFAT, 2 GB to 2 TB): every verdict right, a fake's real
  size found to within a few megabytes (16 MB of 2 TB), and every drive left block for block
  as it was, also when stopped after each step along the way. In QEMU: a genuine drive passed
  and its image was unchanged; a pretend fake that says 256 MB and keeps 160 was found exactly,
  set up at its real size, and then passed; one that wraps round at 128 MB was found exactly,
  with the files its test marks landed on put back. Not yet tried on a real fake stick.*
- **SD card slots and eMMC** (new): the card slot built into most laptops (SD host
  controllers, "SDHCI": O2 Micro, Ricoh, Intel, Broadcom and others) works like a USB card
  reader: put a camera's card in and it shows up in Import and Files (with an SD card
  picture), taken out and it's gone; Files can add copies to it and Disks can erase it,
  unless its write-protect switch is on. SD, SDHC and SDXC cards, four data lines at up to
  50 MHz. The eMMC chip that cheap laptops, tablets and mini PCs keep their storage on is an
  internal disk, where Theos storage can be set up. Not yet: Realtek's own PCIe card readers
  (RTS5227, RTS522A and alike, in many laptops since about 2014), which aren't SDHCI.
- **More input**: drawing tablets and USB touch screens (they point where you touch),
  keyboards' volume, mute and play keys (USB keyboards and laptops' own keyboards alike: the
  volume changes in steps with a notice, and play/pause, next and previous work in Music and
  Videos), and gamepads, joysticks and Xbox 360-style controllers, which drive the games and
  menus as the arrow keys, Space, Esc, Ctrl, Enter and the Shift keys (the pinball flippers). USB
  drives are only changed when you ask: Files can add copies to them (never changing or
  deleting what is already there), and Disks can erase one after two warnings.
- **Phones**: Android phones (MTP, "File transfer"), iPhones and cameras (PTP) show up in Files
  and Import. Browse and copy anything off them; Import's "Import new photos & videos" copies
  everything not imported before (big videos are copied a piece at a time). Phones are only
  read. When a phone is connected, Theos offers to continue working on its newest document
  (Word, Excel, CSV, PDF, text or Markdown, in its Documents or Download folders). Tested with a
  built-in pretend phone (boot option `testphone`); *waiting for a try* with a real phone.
- **Printing** to USB printers in five languages, chosen per printer: driverless IPP over USB
  with PWG raster or AirPrint (URF) raster (most printers since about 2015, every brand), PCL
  (HP and compatibles), PCL 6 and PostScript (Brother, Kyocera, Lexmark, Ricoh, Xerox, Samsung,
  Konica Minolta, Canon imageCLASS lasers). Letter, A4, 4x6 and 5x7; fit or fill; 1, 4 or 9
  photos per page; colour or black & white; copies. The Printers app shows each printer, how
  Theos talks to it, its status and how much ink or toner each cartridge has left (driverless
  printers; low ones in red), prints a test page, and explains printers that only speak
  a closed format (HP host-based, Canon CAPT, Samsung GDI, older Epson and Canon inkjets).
  Checked with test printers and decoders (tools/printtest); *waiting for a try* on a real
  printer.
- **Network printers and scanners** (new): "Find network printers" in the Printers app
  switches on the local network, and the printers and scanners on it show up by themselves:
  a printer on the home network (also a Wi-Fi one, when the computer is cabled to the
  router), or one on a cable straight from the computer. They're found the way AirPrint
  finds them, asked what they can do, and then print and scan exactly as over USB
  (driverless IPP with ink levels and status, eSCL scanning, or PCL and PostScript to older
  ones' port 9100); a printer and its scanner are one device with Print and Scan tabs. The
  strip at the top says where things stand ("On, by cable (192.168.1.37) · 2 printers and
  scanners found") and has Look again. **This is not internet access and can't become it**:
  Theos never learns the way out of the house (it doesn't ask the router for it), refuses
  any address that isn't on its own link, sends with a hop limit of one, listens for
  nothing, has no name lookups and no IPv6, and leaves the network card untouched until
  the switch is on. Wired cards: Intel's and Realtek's. See [network.md](network.md).
  *Checked against a pretend house (27 checks, among them that nothing can be sent or heard
  beyond the link) and, in QEMU, against a real one in a virtual machine: a Debian router
  and CUPS' reference IPP printer, found, printed to and scanned from, with every packet on
  the cable recorded. Waiting for a try with a real printer and a real PC's card.*
- **A second monitor on a laptop's NVIDIA chip** (new): on laptops whose HDMI socket is
  wired to the NVIDIA chip (Dell's Latitude E6430/E6530 with the NVS 5200M, and other
  Fermi chips of 2010 to 2012), Theos starts the chip from its VBIOS and lights the monitor
  at 1920 x 1080: a test picture, then the desktop spread onto it. *Waiting for a try.*
- **Wi-Fi** (new), for the network printers: the Wi-Fi button in Printers lists the
  networks heard (signal, padlock, and why when one can't be joined); pick the house's,
  type its password, Join; it's joined by itself next time. WPA2 (and open networks), all
  of it in Theos: the key from the password, the four-way and group key handshakes, AES
  (CCMP) encryption of every frame. The radio: Intel's Centrino Advanced-N 6205, 6200 and
  Ultimate-N 6300, with Intel's firmware from the stick's `firmware` folder; other Wi-Fi is
  named, with the cable suggested. Same rules as the cable: nothing beyond the link, ever.
  *The station checked against a real router (Linux's hostapd on a simulated radio, 26
  checks: wrong password refused, joined, an address, the printer found and printed to,
  the router's key change); on a real laptop (a Latitude E6530's 6205) it found 9 networks,
  joined the house's WPA2 one and got an address from its router, the first time it ran.*
- **Scanning**: printer-scanners that scan "driverless" (eSCL, also called AirScan or Mopria
  Scan: nearly every one made since about 2017, from HP, Canon, Epson, Brother and others)
  get a **Scan** tab beside Print in the Printers app, with every choice in view as a row of
  buttons (only what the scanner can do is offered):
  - **A photo** or **A document**, which sets the rest to suit (a photo: the glass, colour,
    into Photos; a document: the feeder if there is one, black and white, Letter or A4, a PDF);
  - **From** the glass, the document feeder, or the feeder scanning both sides of each sheet;
  - **Colour** or **Black and white**; **Quality** Quick, Good or Best (about 150, 300 or 600
    dpi, the scanner's nearest, shown beside them);
  - **Size**: the whole glass, a Letter or A4 page, or a 4 x 6 photo;
  - **Save to** Photos (each page a picture, in a dated "Scans" folder) or Documents (all the
    pages as one PDF, each page its real size).

  A stack in the feeder comes through in one go, into one PDF. A document on the glass goes a
  page at a time: "Scan next page" after each, then "Save document". A scan can be cancelled
  (the scanner stops too), the last page scanned shows under the list of printers with where it
  went, and an empty or jammed feeder is said in plain words. The desktop keeps working
  meanwhile. Checked with a built-in pretend scanner with a glass and a two-sided feeder (boot
  option `testscanner`); *waiting for a try* with a real one.

## Sound

- Intel High Definition Audio (the sound chip in nearly every PC since about 2005): the
  computer's jacks (speakers, headphones, optical; each named by its colour and place, and
  whether something is plugged in), and the monitors on an NVIDIA RTX graphics card over
  DisplayPort (their speakers or headphone jack). Works on a Ryzen PC's Realtek chip; AMD and
  NVIDIA sound controllers are told to snoop the processor's caches as Linux does them.
- USB sound devices (USB Audio Class 1 and 2: headsets, USB speakers and headphones, headphone
  DACs) on USB 3 ports. Checked with QEMU's USB sound device; *waiting for a try* with a real
  one.
- **Microphones** (new): HD Audio's inputs (a laptop's built-in microphone, the microphone
  jack with its bias voltage and a +20 dB boost, line in), each with its route to a
  recording converter, and USB microphones and headsets (USB Audio Class 1 and 2, on USB 3
  ports). Settings > Sound lists them.
- **Voice Recorder** (new): record from the microphone (chosen by itself: a USB one, else
  one plugged in, else the built-in one; or the one you pick), with a level meter and the
  recording's shape as it grows; pause and carry on (Space), stop, play it back, then keep it
  (a FLAC file in Music, in a "Recordings" folder, so Music plays it) or throw it away. Up to
  20 minutes.
- Settings > Sound shows what's connected (jacks with something plugged in, monitors, USB sound
  devices; "Show every output" for the rest) and chooses where sound plays: Automatic (a USB
  sound device, else headphones or speakers you plug in, else a monitor's speakers), one of
  them, or every jack at once, each with a Test button; and how loud.
- **How it sounds** (new, Settings > Sound), for everything Theos plays: Bass and Treble (Less,
  Normal, More, Most); **Clearer voices**, which lifts the part of the sound speech is made of
  and takes away the boom that muddies it, for films and the radio; **Even out loud and
  quiet**, which turns quiet parts up and loud parts down slowly, as a TV's night mode does
  (no jumping for the remote between a whisper and an explosion, or between songs). A
  limiter keeps any boost from crackling.

## Screens and graphics

- Works on every Intel, AMD and NVIDIA card through the firmware's screen; Theos names the card
  (Settings > About), uses write-combining and sends only the changed parts of the screen.
  What changed is found once a turn, as tiles of 16 by 16 (`math::diff`), and shared: a
  second monitor showing the same looks only there, and the Recording Studio takes only those
  pixels.
- Screen resolution from a drop-down list, changed at once without a restart: in virtual
  machines the graphics switch modes; on other PCs lower resolutions are drawn at their size
  and scaled smoothly to fill the screen, as a monitor does. Only one bigger than the screen's
  start-up mode needs a restart, after which Theos asks "Keep this resolution?" and goes back
  by itself after 15 seconds.
- The NVIDIA driver (GeForce RTX 20 series and newer) reads the card, its display engine and
  which connectors have monitors, and on RTX 30 series cards lights a second DisplayPort
  monitor when Theos starts. The desktop spreads across both: the pointer and windows move
  between them, windows maximize on the screen they're on, and each screen has its own
  wallpaper. Settings > Display > Screens: Extend (the default), Mirror or Main screen only;
  which screen is the main one; where the second one stands and how they line up. See
  [graphics.md](graphics.md).

## Processor and motherboard

- Starts on "legacy-free" PCs too, which have no old PC timer (PIT) or 8259 interrupt
  controllers, or switch them off: the timer is the processor's own (each core's local APIC),
  its speed measured at start against the HPET or the ACPI timer, and the keyboard and mouse
  come through the I/O APIC. Older PCs without those keep the old way, and so does any PC
  whose new timer doesn't tick (it's checked at start).

- Every processor core is used: photo thumbnails are decoded together, the screen is scaled
  on all cores, and a playing video's pictures are decoded on a core of their own.
- The processor's floating-point and vector unit is used everywhere (SSE2, and AVX2 switched
  on where the processor has it), instead of floating point done in software.
- All of the computer's memory is used for the heap (it stopped at 2 GB), with quick lists for
  small blocks; Settings > This PC shows how much is in use.
- Settings > This PC: the processor (name, cores and threads, its clock live, base and boost
  speeds, temperature and package power: on AMD Ryzen with each chiplet's temperature, on Intel
  Core the hottest core's), Intel's hybrid processors (12th generation and newer) as their
  performance and efficiency cores (a playing video's pictures are decoded on a performance
  core when one is free), the motherboard, BIOS and each memory module (from the firmware's
  SMBIOS tables), and the board's sensors (fans, temperatures, voltages) on Nuvoton
  NCT6779D-NCT6799D chips (most ASUS and MSI boards), ITE IT86xx/IT87xx (most Gigabyte, many
  ASRock) and Fintek F718xx. Intel's readings and the ITE and Fintek chips are *waiting for a
  try*. See [hardware.md](hardware.md).
- **More processors and motherboards** (*waiting for a try*): every core is used on
  processors without MONITOR/MWAIT too (AMD's E-350, Athlon 5350 and their relatives, VIA's,
  and virtual machines), where Theos ran on one; the temperature and clock of AMD processors
  from before Ryzen (Phenom II, Athlon II, FX, the A-series) and the temperature of VIA and
  Zhaoxin ones; and three more families of sensor chip: Nuvoton NCT6683D/6686D/6687D (most
  MSI boards since about 2019), NCT6775F/NCT6776F (boards of 2010-2012) and Winbond
  W83627/W83667 (boards of 2006-2011).

## Laptops

- **Battery**: on a laptop the taskbar shows the battery beside the clock: how full it is, a
  lightning bolt while charging, and the charge in per cent. Click it for Settings > This PC,
  which shows the charge with the time left (or until full: from how fast it's been draining
  over the last couple of minutes, so a burst of work doesn't swing it by hours), the battery's health (what it
  holds now against what it held new), its charge cycles and its model.
- Notices when the charger is plugged in or pulled out, and when the battery runs low (10%)
  and very low (5%). At 3% Theos turns the computer off safely a minute later, unless the
  charger comes.
- **Sleep**: closing the lid, the power button, Sleep in the power menu, a Sleep key, or no
  use for a while (Settings > Display: 30 minutes unless changed; Never is a choice). Opening
  the lid, the power button, a key or a click wakes it as it was. A desktop PC's power button
  opens the power menu instead.
- **Deep sleep** (ACPI S3): everything but the memory switches off, so a battery lasts days
  asleep; waking takes a couple of seconds, with USB, disks, sound and the keyboard and mouse
  set up again. It needs Theos to light the screen again afterwards: on Intel graphics from
  2011 to 2020 (Sandy Bridge to Comet Lake laptops with an LVDS or eDP panel) Theos's own
  driver does, and it's chosen in Settings > Display while it's new (if the screen doesn't
  come back, Theos restarts and saves its log to the stick). Elsewhere sleep is light: the
  screen and its backlight off, disks spun down, the computer still on. Opening the lid wakes
  it from deep sleep too: Theos asks the firmware to make the lid a wake-up source before
  sleeping. If a deep sleep never comes back (the computer had to be switched off), Theos
  notices the next time it starts, says so, and sleeps lightly from then on; its log from
  just before sleeping is in SLEEPLOG.TXT on the stick, and the keyboard lights tell how far
  waking got (see the real PC guide).
- **Hibernate** (new; PCs with Theos storage; works in the test emulator; on a Latitude
  E6530 Theos came back with everything as it was, keyboard and all, but the screen stayed
  dark, which is mended and still to be seen there): in the power menu, between Sleep and
  Restart. Everything in memory is saved to
  Theos storage and the computer switches itself off completely: no battery is used, and a
  flat battery or a pulled plug loses nothing. The next time it's switched on, Theos starts
  as usual until it finds what it saved, puts it back, and you're where you left off, with
  every window as it was and a document you hadn't saved still open ("Back where you left
  off"). It saves only what's in use (a desktop with a document open: about 100 MB, in a
  few seconds), and needs that much free in Theos storage and in memory. It comes back only
  if nothing has changed underneath it: the same computer and screen, the same Theos (an
  update in between starts afresh), and Theos storage exactly as it was left (a stick that
  was used elsewhere in between starts afresh too); then it says why it started afresh. What
  was saved is used once: a start that goes wrong is never tried twice. Boot option
  `nohibernate` leaves it alone.
- **Intel graphics**: Theos's own driver knows the chip (2011 onward), what each output shows
  and the monitors' names (EDID over the chip's I2C), shown in Settings > Display. On Sandy
  and Ivy Bridge (2011-2012: Dell Latitude E6x20 and E6x30, ThinkPad T420 and T430 and
  alike) it lights a monitor plugged into the HDMI or VGA socket, or a docking station's DVI,
  at start or the moment it's plugged in, and the desktop extends onto it, with its sound over
  HDMI (Settings > Sound lists it). On Haswell, Broadwell and Skylake to Comet Lake
  (2013-2020) an HDMI or DVI monitor is lit too (no sound there yet). A VGA monitor that
  doesn't say what it is (a cable or switch box without the data lines) is lit at
  1024 x 768. A VGA monitor works on a Dell Latitude E6530; HDMI and the other generations
  are *waiting for a try*.
- **Laptops with a second, NVIDIA chip**: on some (Dell Latitude E6x30, ThinkPad T and W
  models) the HDMI and DisplayPort sockets are wired to that chip only. Theos now reads which
  sockets are its (from the chip's VBIOS, which the laptop's firmware keeps) and what's
  plugged into them, and says so in the log; it can start such a chip from its VBIOS's
  scripts (Fermi chips; *waiting for a try*); lighting the sockets is being built. VGA on
  those laptops is the Intel chip's and is lit.
- The session's log is left on the Theos stick as LASTLOG.TXT when Theos is turned off or
  restarted from its menu (F12, then S still saves THEOSLOG.TXT at any moment).
- **Brightness**: the brightness keys (with a notice) and Settings > Display. On Intel
  graphics Theos sets the backlight itself, as Linux's Intel driver does; elsewhere through
  the firmware's methods.
- **Touch screens** (new: USB ones and laptops' I2C ones, every finger): a tap clicks, a long
  press (most of a second) right-clicks; one finger swiped in a list or page scrolls it
  (Settings, Files, Music, Videos, Books, the Encyclopedia, Photos' grid and more), holding a
  moment first drags instead; in Paint, the editors, games and on window titles one finger is a
  mouse (drawing, dragging). In a photo, a swipe sideways shows the next or previous one. Two
  fingers scroll anywhere; a two-finger tap right-clicks. With a second monitor, touches land
  on the screen being touched (the laptop's own), not spread across both. Two fingers pinched
  apart or together zoom (in Photos, PDF and Paint). Drawing tablets and pens point and draw as
  before. A finger dragging is smoothed (new: the 1€ filter): slow lines lose the screen's
  jitter (a third as wobbly in the checks), quick ones keep up.
- **On-screen keyboard** (new): once a touch screen has been used, a keyboard button in the
  taskbar opens big keys along the bottom of the screen: letters (Shift once for a capital,
  twice for capitals), a page of numbers and symbols, Delete, Enter, Space, the arrow keys and
  Hide. Every key is a real key press, so every text box in every app takes it (and types
  what the key on the screen says, whatever layout the real keyboard has).
- **Zooming photos** (new): in the photo viewer, + and - (or a pinch) zoom up to 800%, 0 fits
  the photo again, and a zoomed photo can be dragged around.
- **Touchpads and touch screens on I2C**, as nearly every laptop since about 2016 has them
  (HID over I2C, on Intel's and AMD's I2C controllers): the firmware's tables say where they
  are. Precision touchpads get tap to click, two-finger scrolling, a two-finger tap or click
  for the right button, and clicking the pad; others work as a mouse.
- **Older laptops' PS/2 touchpads** get the same: ALPS (Dell Latitude E-series, with the
  pointing stick in the keyboard working too) and Synaptics touchpads are switched to their
  own mode, where they count fingers, so two fingers scroll and a tap clicks (a two-finger tap
  is a right click). Other PS/2 touchpads work as a mouse.
- **Steadier touchpads** (new): one finger's movement is smoothed (the 1€ filter, steadier
  when slow, close behind when quick) inside a small margin a resting finger can wobble in,
  so the pointer stays put while a finger rests and taps (0 pixels of drift in two seconds of
  a wobbling finger, in the checks) and a long swipe goes as far as before.
- The battery is read the way Windows and Linux read it, by running the laptop firmware's own
  ACPI code for it (an AML interpreter, on a core of its own), so it works on laptops of any
  make; checked against 90 laptops' firmware tables. See [hardware.md](hardware.md).
- A laptop's second graphics chip ("Optimus"), switched off while Theos draws with the
  built-in one, is left alone.

## Settings

In sections with a sidebar, saved in Theos storage:

- **Appearance**: background, the highlight colour (see above), and text and icon size (Normal / Large / Extra large, the whole
  desktop scaled, which also helps on 4K screens; **sharp at every size** (new): the
  desktop, its menus, windows' frames, Settings, Files and the other system tools, the
  Calculator, Clock, Calendar, Notes, Contacts, Mail, Show me how, the Voice Recorder and
  Photo Frame are drawn at the screen's own pixels, their words, icons and rounded corners
  as crisp at 1.5 and 2 times as at normal size, and the desktop picture too; the other
  apps are still enlarged as before, for now); Bold text (every word on the screen in
  bold). Seeing: Colours (Normal; Stronger, which makes grey words nearly black and pages
  white while keeping colours and the edges of buttons; or Dark, light words on dark grey,
  for eyes that find white glaring: a filter on the whole picture, so every app follows,
  while pictures keep their own colours: photos, videos, the desktop's background, covers,
  icons and the games' scenes) and
  the Magnifier (a framed lens around the pointer that enlarges what's under it 2, 3 or 4
  times, smoothly; the Windows key with + or - changes it anywhere, and with Esc turns it
  off).
- **Date & time**: 12/24-hour clock, the date next to the clock, and setting the date on a
  calendar and the time from drop-down lists. **Where you are** (new): a region and a town
  (about 120 of them, each with its time zone and summer time) for the sunrise, sunset and
  moon in the Clock and Calendar, Night light at sunset and the Calendar's holidays (which
  country's it shows is said there); nothing leaves the computer.
- **Display**: resolution, the monitor's name and refresh rate, Night light (see above), the
  screens (see above), and the screensaver. **Refresh rate** (new): Automatic, or any rate
  the monitor Theos lights itself offers at its size and its socket carries (from everything
  its EDID lists: detailed timings, CTA modes, standard ones; a 1440p gaming monitor's 60,
  100, 120 and 144 Hz, say). On Intel graphics it changes at once (the monitor lit again
  with the new timing, the desktop's picture as it was); on NVIDIA when it's next lit. The
  main screen's rate is the PC's firmware's (shown, not changeable). Automatic now picks,
  when a monitor's own timing is more than the socket carries, its biggest picture the
  socket does at the rate nearest 60 Hz (a 1440p monitor on an Intel HDMI socket gets 1080p,
  where it got 1024 x 768), and never more than the monitor's own size (a 1440p monitor that
  also lists 4K for consoles isn't sent 4K).
- **Sound**: where sound plays, with a Test button for each, and how loud.
- **Keyboard layouts** (new, under Mouse & keyboard): what the keys type follows the country
  the keyboard was made for. 40 layouts: English (US, US international, UK, Ireland, Dvorak,
  Colemak), German (also Austria and Switzerland), French (also Belgium, Canada and
  Switzerland), Spanish (also Latin America), Italian, Portuguese (also Brazil), Dutch,
  Danish, Norwegian, Swedish, Finnish, Icelandic, Polish, Czech, Slovak, Hungarian,
  Romanian, Croatian, Slovenian, Estonian, Latvian, Lithuanian, Turkish, Greek, Russian,
  Ukrainian, Bulgarian and Serbian. AltGr (the right Alt) types a key's third sign (@ and
  € on a German keyboard); an accent key waits for its letter (´ then e is é; with a space,
  or twice, the accent itself). A **second layout** can be chosen beside the first (Russian
  or Greek beside a Latin one): Alt and Shift together switch, and a notice says which is
  on. Settings lists the layouts in its page to pick from. Ctrl shortcuts go by the key's Latin letter whatever it types, so Ctrl+C is the same
  key on a Russian layout. On PS/2, USB and Bluetooth keyboards alike; the on-screen
  keyboard types what its own keys say. The layouts are the ones every Linux desktop uses
  (xkeyboard-config), turned into Theos's tables by `tools/make-keymaps.py`. *Checked by
  typing through a dozen of them (22 checks in `tools/edittest`) and in the emulator on a
  USB and a PS/2 keyboard; not yet on a real keyboard of each country.* Not yet: layouts
  for scripts Theos's font doesn't have (Hebrew, Arabic, Asian ones), and the desktop's own
  words are English only.
- **Mouse**: the pointer's size (Normal, Large, Extra large: drawn smooth from an outline,
  not blown up), its colour (white, or black for light pages and pictures), and "Shake to
  find it" (on unless switched off: a quick shake from side to side, a few short strokes,
  makes the pointer four times bigger for a moment, then it shrinks back; moving across the
  screen and back to click things doesn't). **Pointer speed** (new: 20 steps, 20% to 400% of
  the mouse's own move, 10 normal, with a step down and up either side; the old Slow, Normal
  and Fast carry over as 6, 10 and 14), "Quicker moves go further" (a slow move at as
  little as 60% for fine work, a quick one at up to 250% to cross the screen), **Scrolling**
  (half, normal, double or triple a notch of the wheel or a touchpad's two-finger notch),
  and a **Touchpad speed** of its own (the same 20 steps). Clicking:
  "Open with one click" (photos, songs, files, folders and documents open with a single
  click; in Files a round tick at each row's left picks it for Rename, Move or Delete without
  opening it), the double-click speed (Normal 0.5 s, Slow 0.8 s, Very slow 1.2 s, for every
  double-click: title bars, words in documents, cells), and "Steady clicks" (on unless
  switched off: the pointer may wobble 10 pixels while the button is down and it's still a
  click, not a drag, so nothing moves by accident).
- **Spelling** (language, and the words you added, with Remove), **This
  PC** and **About**.

## Installing and updating

- Boots from a USB stick on UEFI PCs (Secure Boot can stay on, see
  [secureboot/README.md](../secureboot/README.md)) and older BIOS PCs.
- PCs with a 64-bit processor and 32-bit UEFI firmware (Bay Trail and Cherry Trail tablets
  and mini PCs, the first Intel Macs) start from the same stick (*waiting for a try*; Secure
  Boot must be off on those).
- **Raspberry Pi 4 and Pi 400** (*waiting for a try*): the same Theos built for 64-bit ARM, on
  its own image (`theos-pi.img.xz`) with the Pi's UEFI firmware. All four cores, the screen,
  USB keyboards, mice, drives and sound devices through the Pi's USB 3 controller, turning off
  and restarting, Theos storage on the stick; no SD card, HDMI sound or deep sleep yet. See
  [raspberry-pi.md](raspberry-pi.md).
- **Installing**: while Theos runs from its USB stick, Disks offers "Install Theos here" on the
  internal disk (with a one-time notice at startup). It erases that disk after two warnings,
  copies Theos's boot area from the stick (so it starts on UEFI and old BIOS PCs) and copies
  everything in the stick's Theos storage. Remove the stick and restart.
- **Updating**: an installed Theos updates itself from a USB drive (Disks, "Update from USB"):
  a newly written Theos stick, or the `theos-usb` files copied onto any USB drive. Only the
  system is replaced; photos, documents and settings stay. Theos says whether the USB copy is
  newer, and a power cut during the update leaves the old or the new version. A PC's Theos is
  never put on a Raspberry Pi, or the other way round.

## Diagnostics

- F12 shows the log; S saves it (and what the NVIDIA driver read) to the Theos stick.
- A crash screen with what went wrong and the build, for reporting problems.
- **One app failing no longer stops everything** (new). Theos is one program, which is what
  keeps it small and quick, and the price used to be that a mistake in any app brought up
  the crash screen, and an app stuck in a loop froze the desktop for good. Now each app's
  turn (drawing itself, a click, a key, its share of every tick) is done behind a line
  Theos can come back to: if the app trips (a mistake it notices, or one the processor
  does: reading where there's no memory, dividing by nothing) or doesn't answer for 20
  seconds, only that app is closed, with a notice ("Calculator stopped working and was
  closed. Everything else is as it was."); its window goes and it starts fresh when opened
  again. Work an app has handed to the other cores is covered too: a part that fails is
  given up and the rest goes on. It costs nothing while things work (a dozen instructions a
  turn; nothing is copied or checked in between). The crash screen is still there for
  what isn't an app: the desktop itself and the drivers. *Tried on the PC and ARM builds in
  the emulator by making the Calculator fail each of three ways on purpose (boot option
  `failtest`).* What it can't do: an app that fails while holding one of the few locks
  everything shares still takes the system with it, and a document that wasn't saved in the
  app that failed is lost.
- **Apps as programs of their own** (new). Theos is now a hybrid: still one program for
  everything that has to work together (the drivers, the files, the desktop), with a layer
  above it where an app runs separately, the way apps do on Windows, macOS and Linux. Such
  an app has its own memory and nothing else: it can't read or write anything of Theos's or
  of another app's, can't touch a device, and can't keep the processor (the timer takes it
  back). What it wants (something drawn, the next click or key, more memory) it asks Theos
  for, and Theos checks every request. So whatever goes wrong in it, the worst that happens
  is the notice that it was closed, and every bit of memory it had is back the moment it
  is: nothing is left behind, which the line-drawing above can't promise. The Calculator
  was the first app moved there; its history starts empty each time it opens.
- **An engine for apps that run alongside** (new). The layer above is now an engine apps
  run on, the way apps run on the other systems: each app gets a processor core of its own
  while it works, so a game drawing its 3D table never slows the pointer, the sound or the
  rest of the desktop, and it can share its work out over every core, as the built-in apps
  do. It draws with Theos's own drawing code and fonts (the fonts aren't copied into each
  app: it reads Theos's), gets frames to animate by, every key and click, sound while its
  window is in front, and the files its program is allowed (the games: their best scores).
  All six games now run on it: Neon Grill, Starbase Breach, Solitaire, FreeCell, Mines and
  Sudoku look and play as before, and two games open are two programs that can't touch
  each other. *Tried in the emulator on the PC and ARM builds: every game opened and
  played, a best score read from storage and a new one saved, and Mines made to go wrong ten ways on purpose
  (the same eight as the Calculator, and two in work it had shared out over the cores);
  each time only that game closed, and Theos's memory in use came back to the same figure
  every time. Neon Grill takes 24 ms a picture on the Raspberry Pi 4's four cores, against
  18 ms when it was built in. Not yet tried on a real computer.*
- **The Recording Studio on it too** (new). The studio is now a program on the engine as
  well, and the only one Theos lets see the screen, hear the computer's sound and the
  microphones, see the camera and save into Videos > Recordings: nothing else can, which
  matters most for a thing that sees everything you do. It works as before (scenes,
  sources, the preview, the sound, Ctrl+Alt+R with it closed, the red dot), and its
  pictures are still coded on every core without the desktop waiting. If it fails, the
  computer's sound, the microphone and the camera are let go with it. *Tried in the
  emulator: 19 seconds recorded at 1024 x 768 with the camera, 575 pictures at 5 ms each on
  the Raspberry Pi 4's four cores, the file playing back cleanly in FFmpeg; Ctrl+Alt+R with
  it closed while using the Calculator, recorded and saved; made to go wrong three ways,
  only it closed each time. Not yet tried on a real computer.*
- **Five everyday apps on it too** (new): Experiments, Show me how, Mail, the Camera and
  the Voice Recorder are programs on the engine now, working as before. Mail reads your
  email files from Theos storage and USB drives, the Camera keeps photos in Photos, the
  Voice Recorder keeps recordings in Music: through Theos, which hands each only what its
  program may have (the files for those three, the camera for the Camera, the microphone
  for the Recorder; Experiments and Show me how get none of them). *Tried in the emulator
  on the Raspberry Pi 4 build: ink stirred in Experiments, a mailbox read from a USB stick,
  a photo taken and shown in Photos, a recording made, played back and kept (FFmpeg plays
  the file). Not yet tried on a real computer.*
- **The document and reading apps on it too** (new): Writer, PDF, the Text Editor, Paint,
  Spreadsheets, Books and the Encyclopedia are programs on the engine now, working as
  before: they open what you double-click in Files or find in the search, print on your
  printers, keep where you were in each book, and show their pictures (decoded in the app,
  never in Theos itself, so a broken file can only upset that app). *Tried in the emulator
  on the Raspberry Pi 4 build: a Word newsletter opened and printed on the test printer, a
  PDF, a text file changed and saved, a spreadsheet opened from Files, a book read and its
  place kept, an article looked up; Writer made to go wrong ten ways, only it closed each
  time. Not yet tried on a real computer.*
- **The Clock, Calendar, Notes and Contacts on it too** (new), working as before: alarms
  still ring with the Clock closed and reminders still chime, today's events and birthdays
  still show under the desktop's clock, the search still finds notes and people, and
  Undo still brings back what you just deleted. A timer keeps going when you close the
  Clock and rings when it's done. Every app on the engine now gets a moment to keep its
  work when you close it (a note typed just before closing is kept). *Tried in the emulator
  on the Raspberry Pi 4 build: a note typed and closed at once, kept; a contact deleted and
  brought back with Undo; a one-minute timer ringing with the Clock closed. Not yet tried on
  a real computer.*
- **Music, the Sound Editor and the Video Editor on it too** (new), working as before:
  Music plays (and keeps the computer awake while it does), answers the keyboard's media
  keys, keeps each person's playlists and opens a song in the Sound Editor; the Video
  Editor goes on making your video with its window closed. *Tried in the emulator on the
  Raspberry Pi 4 build: a song played to the end, opened in the Sound Editor, a photo made
  into a five-second video and saved (FFmpeg plays it). Not yet tried on a real computer.*
- **Photos and Photo Frame on it too** (new), working as before: Photos shows your library
  (or the photos on the stick), its favourites and albums, opens on what you double-click
  in Files, edits and saves (keeping the original), prints, sets the desktop picture and
  your picture, and sends copies to the Recycle bin with Undo; Photo Frame keeps the
  screensaver's choices and starts the photos. A broken photo can only upset Photos now:
  it's decoded there, not in Theos itself. *Tried in the emulator on the Raspberry Pi 4
  build. Not yet tried on a real computer.*
- **Videos on it too** (new), working as before: it plays with its sound, full screen,
  answers the play key, keeps the computer awake while playing and carries on where you
  stopped. Its pictures still go through the graphics chip where Theos can use it (the
  display engine's overlay plane, and the video engine for H.264), as Theos's own services.
  Double-clicking a video in Files now plays it in Videos, and a song in Music. *Tried in
  the emulator on the Raspberry Pi 4 build: three videos played, full screen and back, a
  place kept after a restart, a video opened from Files. Not yet tried on a real
  computer.*
- **The 3D Viewer and the 3D Editor on it too** (new), working as before, which makes it
  every app: the Viewer still has the graphics chip draw its models where Theos can use the
  chip's render engine, the Editor still takes all three mouse buttons and lets G, R and S
  follow the pointer, Edit still hands the Viewer's model to the Editor, and a model the
  Editor saves shows up in the Viewer straight away. *Tried in the emulator on the
  Raspberry Pi 4 build: a model shown, turned and ray traced, edited, moved with G, the view
  turned, rendered and saved. Not yet tried on a real computer.* Settings, Files, Disks,
  Import, Printers and Backup stay part of Theos itself: they are the system's own tools.

## Planned

Faster decoding of 1080p and 4K video (all cores); HDMI monitors and their sound; more native
graphics drivers; on the Raspberry Pi, SD cards, HDMI sound and the Pi 5. More apps, in the
order they're planned: [app-plans.md](app-plans.md). No internet, ever: Theos stays offline on purpose (the local network reaches the house's printers and nothing further: [network.md](network.md)); Wi-Fi drivers for more chips (Intel's newer ones, Realtek's, MediaTek's).
