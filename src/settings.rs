//! User settings, saved as a small text file ("Settings.txt") in the Theos library.

use alloc::format;
use alloc::string::String;

use crate::gfx::rgb;

/// Desktop background colours: (name, top of gradient, bottom of gradient).
pub const BACKGROUNDS: [(&str, u32, u32); 5] = [
    ("Blue", rgb(214, 230, 252), rgb(140, 176, 236)),
    ("Green", rgb(222, 244, 230), rgb(120, 196, 166)),
    ("Purple", rgb(238, 228, 252), rgb(176, 150, 232)),
    ("Gray", rgb(242, 244, 247), rgb(180, 188, 200)),
    ("Warm", rgb(254, 236, 220), rgb(240, 170, 140)),
];

/// Text and icon sizes and their scale (in halves: 2 = 1x, 3 = 1.5x, 4 = 2x).
pub const SIZES: [(&str, u32); 3] = [("Normal", 2), ("Large", 3), ("Extra large", 4)];

/// Mouse speeds (percent of normal): what `mouse` (the old three) meant, kept so a
/// Settings.txt from before the finer speeds reads the same.
pub const MOUSE: [(&str, i32); 3] = [("Slow", 50), ("Normal", 100), ("Fast", 180)];
/// Pointer speeds 1 to 20 (10 is normal): percent of the mouse's (or touchpad's) own move.
/// 6, 10 and 14 are the old Slow, Normal and Fast.
pub const POINTER_SPEEDS: [i32; 20] = [20, 25, 30, 35, 40, 50, 60, 70, 85, 100, 115, 130, 150, 180, 210, 240, 270, 300, 340, 400];
/// How far a notch of the wheel (or a touchpad's two-finger notch) scrolls: percent of one.
pub const SCROLL_SPEEDS: [(&str, i32); 4] = [("Half", 50), ("Normal", 100), ("Double", 200), ("Triple", 300)];

/// Percent of the move for pointer speed `n` (1..=20).
pub fn pointer_percent(n: u8) -> i32 {
    POINTER_SPEEDS[(n.clamp(1, 20) - 1) as usize]
}
/// How long a double-click may take (ticks, 100 a second).
pub const DOUBLE_CLICK: [(&str, u64); 3] = [("Normal", 50), ("Slow", 80), ("Very slow", 120)];
/// Reading aloud: the voice, and how fast (percent of the normal length: bigger is slower).
pub const VOICES: [&str; 2] = ["Lower", "Higher"];
pub const SPEECH_SPEEDS: [(&str, u32); 3] = [("Slow", 130), ("Normal", 100), ("Fast", 82)];
/// Apps a grown-up can let kids use in kids mode (the games go together), and the ones on
/// at first.
pub const KIDS_CHOICES: [(&str, &[crate::desktop::App]); 16] = {
    use crate::desktop::App::*;
    [
        ("Photos", &[Photos]),
        ("Photo Frame", &[PhotoFrame]),
        ("Videos", &[Videos]),
        ("Music", &[Music]),
        ("Paint", &[Paint]),
        ("Books", &[Books]),
        ("Encyclopedia", &[Encyclopedia]),
        ("Games", &[Mines, Solitaire, FreeCell, Sudoku, Pinball, Shooter]),
        ("Calculator", &[Calculator]),
        ("Calendar", &[Calendar]),
        ("Writer", &[Writer]),
        ("Text Editor", &[TextEdit]),
        ("Show me how", &[Guide]),
        ("Clock", &[Clock]),
        ("Notes", &[Notes]),
        ("Experiments", &[Lab]),
    ]
};
/// Which of KIDS_CHOICES are on at first (bits).
pub const KIDS_DEFAULT: u32 = 0b1001_0001_1111_1101;
/// Kids mode's screen time: a break after this long (minutes; 0 = no breaks), and bedtime
/// (minutes after midnight; 0 = none), which lasts until six in the morning.
pub const BREAKS: [(&str, u64); 6] = [("Off", 0), ("30 min", 30), ("45 min", 45), ("1 hour", 60), ("1.5 hours", 90), ("2 hours", 120)];
pub const BEDTIMES: [(&str, u32); 8] = [("Off", 0), ("7:00 PM", 1140), ("7:30 PM", 1170), ("8:00 PM", 1200), ("8:30 PM", 1230), ("9:00 PM", 1260), ("9:30 PM", 1290), ("10:00 PM", 1320)];
/// No grown-up PIN chosen yet.
pub const NO_PIN: u32 = 10_000;

/// How the screen's colours are shown (gfx::Filter), and the magnifier's zoom (1 = off).
pub const COLOURS: [&str; 3] = ["Normal", "Stronger", "Dark"];
/// Night light: when, and how warm (the screen's light as a lamp's, in kelvin).
pub const NIGHT: [&str; 4] = ["Off", "Evenings", "Always", "Sunset to sunrise"];
pub const WARMTH: [(&str, f32); 3] = [("Warm", 4500.0), ("Warmer", 3400.0), ("Warmest", 2700.0)];
pub const MAGNIFIER: [(&str, usize); 4] = [("Off", 1), ("2x", 2), ("3x", 3), ("4x", 4)];
/// Pointer sizes (times normal).
pub const POINTER_SIZES: [(&str, usize); 3] = [("Normal", 1), ("Large", 2), ("Extra large", 3)];

/// What the screen shows when the computer isn't used.
/// (In the order they were added: Settings.txt keeps the number.)
pub const SAVERS: [&str; 7] = ["Show photos", "Show the clock", "Do nothing", "Swirling ink", "A rainy pond", "Planets", "Mandelbrot set"];
/// Bass and treble, in Settings > Sound: what they're called and how many dB.
pub const TONE_STEPS: [(&str, f32); 4] = [("Less", -6.0), ("Normal", 0.0), ("More", 6.0), ("Most", 10.0)];
/// How loud everything is (percent), in Settings > Sound.
pub const VOLUMES: [(&str, u8); 4] = [("Quiet", 25), ("Medium", 50), ("Loud", 75), ("Full", 100)];
/// Minutes without use before it starts.
pub const SAVER_WAIT: [(&str, u64); 6] = [("1 minute", 1), ("5 minutes", 5), ("10 minutes", 10), ("15 minutes", 15), ("30 minutes", 30), ("1 hour", 60)];
/// Minutes without use before the computer sleeps (0: never).
pub const SLEEP_WAIT: [(&str, u64); 6] = [("Never", 0), ("10 minutes", 10), ("15 minutes", 15), ("30 minutes", 30), ("1 hour", 60), ("2 hours", 120)];
/// Brightness steps in Settings > Display (per cent).
pub const BRIGHTNESS: [(&str, u8); 5] = [("20%", 20), ("40%", 40), ("60%", 60), ("80%", 80), ("100%", 100)];
/// Seconds each photo stays on screen.
pub const SLIDE_TIME: [(&str, u64); 5] = [("5 seconds", 5), ("10 seconds", 10), ("20 seconds", 20), ("30 seconds", 30), ("1 minute", 60)];

/// How two screens are used: one desktop across both, the same on both, or only the main one.
pub const SCREENS: [&str; 3] = ["Extend", "Mirror", "Main screen only"];
/// Where the second screen is, next to the first (the one the PC starts on).
pub const SIDES: [&str; 4] = ["Left", "Right", "Above", "Below"];
/// How the two line up where they meet: side by side, or one above the other.
pub const ALIGNS_SIDE: [&str; 3] = ["Tops", "Middles", "Bottoms"];
pub const ALIGNS_STACKED: [&str; 3] = ["Left edges", "Middles", "Right edges"];

/// The desktop needs at least this many (scaled) pixels for every window to fit.
pub const MIN_W: usize = 1000;
pub const MIN_H: usize = 620;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub background: usize,
    pub size: usize,
    pub clock24: bool,
    pub show_date: bool,
    pub mouse: usize,
    /// The "install Theos on this computer" notice was shown.
    pub install_notice: bool,
    /// Screensaver: index into SAVERS.
    pub saver: usize,
    pub saver_wait: usize,
    pub slide_time: usize,
    /// Photos in a mixed-up order (else in folder order).
    pub shuffle: bool,
    /// Spelling: index into spell::CHOICES (English (US), English (UK), off).
    pub spelling: usize,
    /// The resolution the desktop is shown at; (0, 0) = the mode the screen started in.
    pub resolution: (u32, u32),
    /// Two screens: how they're used (SCREENS), which is the main one (0: the screen the PC
    /// starts on, 1: the second), where the second is next to the first (SIDES, as they stand
    /// on the desk, whichever is the main one) and how they line up (0: tops or left edges,
    /// 1: middles, 2: bottoms or right edges).
    pub screens: usize,
    pub main_screen: usize,
    pub side: usize,
    pub align: usize,
    /// The taskbar (dock) on every screen of an extended desktop, not only the main one.
    pub dock_all: bool,
    /// Where sound plays (crate::hda: AUTO, ALL_JACKS or an output's key), and how loud
    /// (percent).
    pub sound_out: u32,
    pub volume: u8,
    /// Bass and treble (indexes into TONE_STEPS), a lift where speech is clearest, and loud
    /// and quiet evened out (`soundfx`).
    pub bass: usize,
    pub treble: usize,
    pub voices: bool,
    pub even: bool,
    /// Night light (NIGHT: off, evenings, always) and how warm (WARMTH); the highlight colour
    /// (0: Theos's blue, 1: picked out of the background).
    pub night: usize,
    pub warmth: usize,
    pub accent: usize,
    /// Move the clock for daylight saving time (US rules), and whether it shows daylight
    /// saving time now (None: not known yet, worked out from the date at the next check).
    pub dst_auto: bool,
    pub dst_on: Option<bool>,
    /// Sleep after this long unused (index into SLEEP_WAIT), and when a laptop's lid closes.
    pub sleep_wait: usize,
    pub lid_sleep: bool,
    /// Deep sleep (memory only kept, almost no battery) where it works, else light sleep.
    pub deep_sleep: bool,
    /// Deep sleep was chosen in Settings (needed where it's new: Intel graphics).
    pub deep_chosen: bool,
    /// A deep sleep is under way (still set at start: it never came back).
    pub deep_pending: bool,
    /// The pointer: how big (POINTER_SIZES), black instead of white, and shaking the mouse
    /// makes it big for a moment.
    pub pointer: usize,
    pub pointer_dark: bool,
    pub shake_find: bool,
    /// Clicks: how long a double-click may take (DOUBLE_CLICK), one click opens things, and a
    /// wobble during a click isn't a drag.
    pub dbl_speed: usize,
    pub one_click: bool,
    pub steady: bool,
    /// The pointer's speed for a mouse and for a touchpad (1..=20, POINTER_SPEEDS), quicker
    /// moves of the mouse going further, and how far the wheel scrolls (SCROLL_SPEEDS).
    pub pointer_speed: u8,
    pub pad_speed: u8,
    pub pointer_accel: bool,
    /// The keyboard's layout (its place in `keymaps::LAYOUTS`), and a second one switched to
    /// with Alt+Shift (0: none; else its place plus one).
    pub keyboard: u8,
    pub keyboard2: u8,
    pub scroll: usize,
    /// The refresh rate wanted for monitors Theos switches on itself, in hundredths of a
    /// hertz (0: each monitor's own choice).
    pub refresh: u32,
    /// Where the computer is: a town in `places::PLACES` (its number plus one; 0: not said),
    /// for sunrise, sunset and the moon.
    pub place: u16,
    /// Reading aloud: the voice (VOICES), how fast (SPEECH_SPEEDS), and notices read out.
    pub voice: usize,
    pub speech_speed: usize,
    pub read_notices: bool,
    /// The natural voice when there is one (a Piper voice in the Voices folder).
    pub natural_voice: bool,
    /// Seeing: colours (COLOURS), all text bold, and the magnifier (MAGNIFIER).
    pub colours: usize,
    pub bold_text: bool,
    pub magnifier: usize,
    /// Kids mode: on, the grown-up PIN (NO_PIN: none yet), and the apps allowed (bits of
    /// KIDS_CHOICES).
    pub kids: bool,
    pub kids_pin: u32,
    pub kids_apps: u32,
    /// Screen time in kids mode: BREAKS and BEDTIMES.
    pub kids_break: usize,
    pub bedtime: usize,
    /// Deep idle states for the processor's cores (`cpu::set_deep_idle`): 0 not tried on
    /// this computer yet, 1 being tried (a start that finds this knows the last try never
    /// got as far as saying it worked), 2 works, 3 leave it off.
    pub deep_idle: u8,
    /// The graphics chip's own engines (`intelgt`: the blitter, the video decoder), marked the
    /// same way in the two low bits (0 not tried here yet, 1 being tried, 2 work, 3 leave them
    /// alone); above them, which revision of Theos's engine code the mark is about
    /// (`intelgt::REV`: changed code is tried afresh).
    pub engines: u8,
    /// The local network (printers and scanners in the house; never the internet) is on.
    pub local_network: bool,
}

impl Settings {
    /// These settings with the computer's own (screens, sound output, sleep, daylight
    /// saving, the processor's idle states, the local network) taken from `from`: what's the
    /// same whoever is using it (`people.rs`).
    pub fn with_computer(mut self, from: &Settings) -> Settings {
        self.install_notice = from.install_notice;
        self.resolution = from.resolution;
        self.screens = from.screens;
        self.main_screen = from.main_screen;
        self.refresh = from.refresh;
        self.place = from.place;
        self.side = from.side;
        self.align = from.align;
        self.sound_out = from.sound_out;
        self.dst_auto = from.dst_auto;
        self.dst_on = from.dst_on;
        self.sleep_wait = from.sleep_wait;
        self.lid_sleep = from.lid_sleep;
        self.deep_sleep = from.deep_sleep;
        self.deep_chosen = from.deep_chosen;
        self.deep_pending = from.deep_pending;
        self.deep_idle = from.deep_idle;
        self.engines = from.engines;
        self.local_network = from.local_network;
        self
    }

    /// The computer's own settings are the same in both.
    pub fn same_computer(&self, other: &Settings) -> bool {
        self.with_computer(other) == *self
    }

    /// A new person's settings: the defaults, with the computer's own from `from`.
    pub fn for_new_person(from: &Settings, screen_w: usize, screen_h: usize) -> Settings {
        Settings::defaults(screen_w, screen_h).with_computer(from)
    }

    /// First-boot defaults: bigger text on very high-resolution screens.
    pub fn defaults(screen_w: usize, screen_h: usize) -> Settings {
        let mut s = Settings {
            background: crate::wallpaper::DEFAULT,
            size: 0,
            clock24: false,
            show_date: true,
            mouse: 1,
            install_notice: false,
            saver: 0,
            saver_wait: 1,
            slide_time: 1,
            shuffle: true,
            spelling: 0,
            resolution: (0, 0),
            screens: 0,
            main_screen: 0,
            side: 1,
            align: 1,
            dock_all: true,
            sound_out: crate::hda::AUTO,
            volume: 100,
            bass: 1,
            treble: 1,
            voices: false,
            even: false,
            night: 0,
            warmth: 1,
            accent: 0,
            dst_auto: true,
            dst_on: None,
            sleep_wait: 3,
            lid_sleep: true,
            deep_sleep: true,
            deep_chosen: false,
            deep_pending: false,
            pointer: 0,
            pointer_dark: false,
            shake_find: true,
            dbl_speed: 0,
            one_click: false,
            steady: true,
            pointer_speed: 10,
            pad_speed: 10,
            pointer_accel: false,
            keyboard: 0,
            keyboard2: 0,
            scroll: 1,
            refresh: 0,
            place: 0,
            voice: 0,
            speech_speed: 1,
            read_notices: false,
            natural_voice: true,
            colours: 0,
            bold_text: false,
            magnifier: 0,
            kids: false,
            kids_pin: NO_PIN,
            kids_apps: KIDS_DEFAULT,
            kids_break: 0,
            bedtime: 0,
            deep_idle: 0,
            engines: 0,
            local_network: false,
        };
        for i in (0..SIZES.len()).rev() {
            if screen_w >= 2400 && s.size_fits(i, screen_w, screen_h) {
                s.size = i;
                break;
            }
        }
        s
    }

    /// The reading-aloud voice these settings choose.
    pub fn speech_voice(&self) -> crate::speech::Voice {
        let mut v = if self.voice == 1 { crate::speech::Voice::HIGHER } else { crate::speech::Voice::LOWER };
        v.slow = SPEECH_SPEEDS[self.speech_speed.min(SPEECH_SPEEDS.len() - 1)].1 as f32 / 100.0;
        v
    }

    /// An app a child may open now (everything, outside kids mode).
    pub fn kids_allow(&self, app: crate::desktop::App) -> bool {
        !self.kids || KIDS_CHOICES.iter().enumerate().any(|(i, (_, apps))| self.kids_apps & (1 << i) != 0 && apps.contains(&app))
    }

    pub fn filter(&self) -> crate::gfx::Filter {
        match self.colours {
            1 => crate::gfx::Filter::Stronger,
            2 => crate::gfx::Filter::Dark,
            _ => crate::gfx::Filter::Normal,
        }
    }

    pub fn scale(&self) -> u32 {
        SIZES[self.size.min(SIZES.len() - 1)].1
    }

    /// Would size `i` leave enough room on this screen?
    pub fn size_fits(&self, i: usize, screen_w: usize, screen_h: usize) -> bool {
        let s = SIZES[i].1 as usize;
        screen_w * 2 / s >= MIN_W && screen_h * 2 / s >= MIN_H
    }

    /// An extended desktop: the second screen next to the first as `side` and `align` say.
    /// Returns the desktop's size and each screen's place in it (x, y, w, h), for screens of
    /// `one` and `two` pixels.
    pub fn arrange(&self, one: (usize, usize), two: (usize, usize)) -> ((usize, usize), [(usize, usize, usize, usize); 2]) {
        let (w1, h1, w2, h2) = (one.0 as i64, one.1 as i64, two.0 as i64, two.1 as i64);
        let line = |len1: i64, len2: i64| match self.align {
            0 => 0,
            2 => len1 - len2,
            _ => (len1 - len2) / 2,
        };
        let (x2, y2) = match self.side {
            0 => (-w2, line(h1, h2)),
            2 => (line(w1, w2), -h2),
            3 => (line(w1, w2), h1),
            _ => (w1, line(h1, h2)),
        };
        let (x0, y0) = (x2.min(0), y2.min(0));
        let size = ((w1.max(x2 + w2) - x0) as usize, (h1.max(y2 + h2) - y0) as usize);
        (size, [((-x0) as usize, (-y0) as usize, one.0, one.1), ((x2 - x0) as usize, (y2 - y0) as usize, two.0, two.1)])
    }

    pub fn to_text(&self) -> String {
        let mut t = self.to_text_old();
        t += &format!("pointer={}\npointer_dark={}\nshake_find={}\n", self.pointer, self.pointer_dark as u8, self.shake_find as u8);
        t += &format!("dbl_speed={}\none_click={}\nsteady={}\n", self.dbl_speed, self.one_click as u8, self.steady as u8);
        t += &format!("pointer_speed={}\npad_speed={}\npointer_accel={}\nscroll={}\nrefresh={}\nplace={}\n", self.pointer_speed, self.pad_speed, self.pointer_accel as u8, self.scroll, self.refresh, self.place);
        t += &format!("voice={}\nspeech_speed={}\nread_notices={}\nnatural_voice={}\n", self.voice, self.speech_speed, self.read_notices as u8, self.natural_voice as u8);
        t += &format!("colours={}\nbold_text={}\nmagnifier={}\n", self.colours, self.bold_text as u8, self.magnifier);
        t += &format!("kids={}\nkids_pin={}\nkids_apps={}\n", self.kids as u8, self.kids_pin, self.kids_apps);
        t += &format!("kids_break={}\nbedtime={}\n", self.kids_break, self.bedtime);
        t += &format!("keyboard={}\nkeyboard2={}\n", self.keyboard, self.keyboard2);
        t += &format!("deep_idle={}\nengines={}\n", self.deep_idle, self.engines);
        t += &format!("local_network={}\n", self.local_network as u8);
        t += &format!("bass={}\ntreble={}\nvoices={}\neven={}\n", self.bass, self.treble, self.voices as u8, self.even as u8);
        t += &format!("night={}\nwarmth={}\naccent={}\n", self.night, self.warmth, self.accent);
        t
    }

    /// The sound choices as `soundfx` takes them.
    pub fn tone(&self) -> crate::soundfx::Tone {
        crate::soundfx::Tone { bass: TONE_STEPS[self.bass.min(TONE_STEPS.len() - 1)].1, treble: TONE_STEPS[self.treble.min(TONE_STEPS.len() - 1)].1, voices: self.voices, even: self.even }
    }

    fn to_text_old(&self) -> String {
        format!(
            "background={}\nsize={}\nclock24={}\nshow_date={}\nmouse={}\ninstall_notice={}\nsaver={}\nsaver_wait={}\nslide_time={}\nshuffle={}\nspelling={}\nresolution={}x{}\nscreens={}\nmain_screen={}\nside={}\nalign={}\ndock_all={}\nsound_out={}\nvolume={}\ndst={}\ndst_on={}\nsleep_wait={}\nlid_sleep={}\ndeep_sleep={}\ndeep_chosen={}\ndeep_pending={}\n",
            self.background, self.size, self.clock24 as u8, self.show_date as u8, self.mouse, self.install_notice as u8, self.saver, self.saver_wait, self.slide_time, self.shuffle as u8, self.spelling, self.resolution.0, self.resolution.1,
            self.screens, self.main_screen, self.side, self.align, self.dock_all as u8, self.sound_out, self.volume,
            self.dst_auto as u8,
            match self.dst_on { Some(true) => 1, Some(false) => 0, None => 2 },
            self.sleep_wait,
            self.lid_sleep as u8,
            self.deep_sleep as u8,
            self.deep_chosen as u8,
            self.deep_pending as u8
        )
    }

    pub fn from_text(text: &str, screen_w: usize, screen_h: usize) -> Settings {
        let mut s = Settings::defaults(screen_w, screen_h);
        // (A Settings.txt from before the finer pointer speeds: its Slow, Normal or Fast.)
        let mut finer = false;
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let n: usize = v.trim().parse().unwrap_or(usize::MAX);
            if k.trim() == "resolution" {
                let mut it = v.trim().split('x').map(|p| p.trim().parse::<u32>().unwrap_or(0));
                if let (Some(rw), Some(rh)) = (it.next(), it.next()) {
                    s.resolution = (rw, rh);
                }
                continue;
            }
            match k.trim() {
                "background" if n < crate::wallpaper::COUNT => s.background = n,
                "size" if n < SIZES.len() => s.size = n,
                "clock24" if n <= 1 => s.clock24 = n == 1,
                "show_date" if n <= 1 => s.show_date = n == 1,
                "mouse" if n < MOUSE.len() => s.mouse = n,
                "install_notice" if n <= 1 => s.install_notice = n == 1,
                "saver" if n < SAVERS.len() => s.saver = n,
                "saver_wait" if n < SAVER_WAIT.len() => s.saver_wait = n,
                "slide_time" if n < SLIDE_TIME.len() => s.slide_time = n,
                "shuffle" if n <= 1 => s.shuffle = n == 1,
                "spelling" if n < crate::spell::CHOICES.len() => s.spelling = n,
                "screens" if n < SCREENS.len() => s.screens = n,
                "main_screen" if n <= 1 => s.main_screen = n,
                "side" if n < SIDES.len() => s.side = n,
                "align" if n < ALIGNS_SIDE.len() => s.align = n,
                "dock_all" if n <= 1 => s.dock_all = n == 1,
                "sound_out" if n <= u32::MAX as usize => s.sound_out = n as u32,
                "volume" if n <= 100 => s.volume = n as u8,
                "bass" if n < TONE_STEPS.len() => s.bass = n,
                "treble" if n < TONE_STEPS.len() => s.treble = n,
                "voices" if n <= 1 => s.voices = n == 1,
                "even" if n <= 1 => s.even = n == 1,
                "night" if n < NIGHT.len() => s.night = n,
                "warmth" if n < WARMTH.len() => s.warmth = n,
                "accent" if n <= 1 => s.accent = n,
                "dst" if n <= 1 => s.dst_auto = n == 1,
                "dst_on" if n <= 1 => s.dst_on = Some(n == 1),
                "sleep_wait" if n < SLEEP_WAIT.len() => s.sleep_wait = n,
                "lid_sleep" if n <= 1 => s.lid_sleep = n == 1,
                "deep_sleep" if n <= 1 => s.deep_sleep = n == 1,
                "deep_chosen" if n <= 1 => s.deep_chosen = n == 1,
                "deep_pending" if n <= 1 => s.deep_pending = n == 1,
                "pointer" if n < POINTER_SIZES.len() => s.pointer = n,
                "pointer_dark" if n <= 1 => s.pointer_dark = n == 1,
                "shake_find" if n <= 1 => s.shake_find = n == 1,
                "dbl_speed" if n < DOUBLE_CLICK.len() => s.dbl_speed = n,
                "one_click" if n <= 1 => s.one_click = n == 1,
                "steady" if n <= 1 => s.steady = n == 1,
                "pointer_speed" if (1..=20).contains(&n) => {
                    s.pointer_speed = n as u8;
                    finer = true;
                }
                "pad_speed" if (1..=20).contains(&n) => s.pad_speed = n as u8,
                "pointer_accel" if n <= 1 => s.pointer_accel = n == 1,
                "keyboard" if n < 250 => s.keyboard = n as u8,
                "keyboard2" if n < 250 => s.keyboard2 = n as u8,
                "scroll" if n < SCROLL_SPEEDS.len() => s.scroll = n,
                "refresh" if n <= 100_000 => s.refresh = n as u32,
                "place" if n <= crate::places::PLACES.len() => s.place = n as u16,
                "voice" if n < VOICES.len() => s.voice = n,
                "speech_speed" if n < SPEECH_SPEEDS.len() => s.speech_speed = n,
                "read_notices" if n <= 1 => s.read_notices = n == 1,
                "natural_voice" if n <= 1 => s.natural_voice = n == 1,
                "colours" if n < COLOURS.len() => s.colours = n,
                "bold_text" if n <= 1 => s.bold_text = n == 1,
                "magnifier" if n < MAGNIFIER.len() => s.magnifier = n,
                "kids" if n <= 1 => s.kids = n == 1,
                "kids_pin" if n <= NO_PIN as usize => s.kids_pin = n as u32,
                "kids_apps" if n < 1 << KIDS_CHOICES.len() => s.kids_apps = n as u32,
                "kids_break" if n < BREAKS.len() => s.kids_break = n,
                "bedtime" if n < BEDTIMES.len() => s.bedtime = n,
                "deep_idle" if n <= 3 => s.deep_idle = n as u8,
                "engines" if n <= 255 => s.engines = n as u8,
                "local_network" => s.local_network = n != 0,
                _ => {}
            }
        }
        if !s.size_fits(s.size, screen_w, screen_h) {
            s.size = 0;
        }
        if !finer {
            s.pointer_speed = [6, 10, 14][s.mouse.min(2)];
            s.pad_speed = s.pointer_speed;
        }
        s
    }

    /// "3:07 PM" or "15:07".
    pub fn clock_text(&self, h: u8, m: u8) -> String {
        if self.clock24 {
            format!("{:02}:{:02}", h, m)
        } else {
            let h12 = if h % 12 == 0 { 12 } else { h % 12 };
            format!("{}:{:02} {}", h12, m, if h < 12 { "AM" } else { "PM" })
        }
    }
}

pub const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// The 24-hour clock setting, for text drawn away from the settings (file lists' times).
static CLOCK24: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_clock24(on: bool) {
    CLOCK24.store(on, core::sync::atomic::Ordering::Relaxed);
}

#[allow(dead_code)] // (the separate apps use it)
pub fn clock24() -> bool {
    CLOCK24.load(core::sync::atomic::Ordering::Relaxed)
}

/// When a file was last changed, from its FAT-style time, as people say it: "Today, 3:07 PM",
/// "Yesterday, 9:15 AM", "Mon, 9:15 AM" (this week), "Nov 28" (this year), "Nov 28, 2024";
/// empty if the file doesn't say.
pub fn when_text(fat: u32) -> String {
    if fat == 0 {
        return String::new();
    }
    let (y, mo, d) = (1980 + (fat >> 25) as u16, ((fat >> 21) & 15) as u8, ((fat >> 16) & 31) as u8);
    let (h, mi) = (((fat >> 11) & 31) as u8, ((fat >> 5) & 63) as u8);
    if !(1..=12).contains(&mo) || d == 0 {
        return String::new();
    }
    let clock = if CLOCK24.load(core::sync::atomic::Ordering::Relaxed) {
        format!("{:02}:{:02}", h, mi)
    } else {
        format!("{}:{:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, mi, if h < 12 { "AM" } else { "PM" })
    };
    let (ty, tm, td) = crate::rtc::date();
    let days = |y: u16, m: u8, d: u8| -> i64 {
        // Days since 1970 (civil calendar).
        let (y, m) = if m <= 2 { (y as i64 - 1, m as i64 + 9) } else { (y as i64, m as i64 - 3) };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * m + 2) / 5 + d as i64 - 1;
        era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
    };
    let ago = days(ty, tm, td) - days(y, mo, d);
    const SHORT_DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    match ago {
        0 => format!("Today, {}", clock),
        1 => format!("Yesterday, {}", clock),
        2..=6 => format!("{}, {}", SHORT_DAYS[(days(y, mo, d) + 4).rem_euclid(7) as usize], clock),
        _ if y == ty => format!("{} {}", MONTHS[mo as usize - 1], d),
        _ => format!("{} {}, {}", MONTHS[mo as usize - 1], d, y),
    }
}
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Day of the week (0 = Sunday), Sakamoto's method.
pub fn weekday(y: u16, m: u8, d: u8) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let mut y = y as i32;
    if m < 3 {
        y -= 1;
    }
    ((y + y / 4 - y / 100 + y / 400 + T[(m as usize - 1) % 12] + d as i32) % 7) as usize
}

/// "Thursday, Nov 20".
pub fn days_in_month(y: u16, m: u8) -> u8 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// "Sat, Nov 21", for the dock.
pub fn short_date_text(y: u16, m: u8, d: u8) -> String {
    let day = DAYS[weekday(y, m, d)];
    format!("{}, {} {}", &day[..3.min(day.len())], MONTHS[(m as usize).clamp(1, 12) - 1], d)
}

/// "Saturday, November 21", for the desktop.
pub fn long_date_text(y: u16, m: u8, d: u8) -> String {
    const LONG: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    format!("{}, {} {}", DAYS[weekday(y, m, d)], LONG[(m as usize).clamp(1, 12) - 1], d)
}
