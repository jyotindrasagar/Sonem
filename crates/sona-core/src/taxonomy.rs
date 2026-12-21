//! Vocabulary: maps the words people put in file and folder names to
//! canonical tags, UCS-style categories, domains and instruments.
//!
//! Line format:  synonyms... => tag ; CATEGORY ; domain ; flags
//! flags: inst (an instrument/drum name), loop, oneshot, full, stem, amb, tonal

use std::collections::HashMap;
use std::sync::OnceLock;

const VOCAB: &str = r#"
# ---- music: kinds ------------------------------------------------------------
loop loops looped looping lp => loop ; ; ; loop
oneshot oneshots one-shot shot shots os hit hits => one-shot ; ; ; oneshot
music song songs track tracks bgm backgroundmusic soundtrack score cue cues underscore instrumental => music ; MUSIC ; music ; full
stem stems => stem ; MUSIC ; music ; stem
stinger stingers sting stings => stinger ; MUSIC ; music
jingle jingles => jingle ; MUSIC ; music
gamemusic chiptune 8bit => game music ; MUSIC ; music
menu menumusic => menu ; ; ;
# ---- music: drums ---------------------------------------------------------------
kick kicks kik bd bassdrum kickdrum => kick ; DRUMS ; music ; inst
snare snares sd snr rimshot rim => snare ; DRUMS ; music ; inst
clap claps clp handclap => clap ; DRUMS ; music ; inst
hihat hihats hh hat hats chh ohh closedhat openhat hi-hat => hi-hat ; DRUMS ; music ; inst
cymbal cymbals cym => cymbal ; DRUMS ; music ; inst
crash crashes => crash ; DRUMS ; music ; inst
ride rides => ride ; DRUMS ; music ; inst
splash => splash ; ; ;
tom toms floortom => tom ; DRUMS ; music ; inst
808 808s => 808 ; BASS ; music ; inst
drum drums drumloop drumloops breakbeat break breaks beat beats groove grooves => drums ; DRUMS ; music
top tops toploop toploops => top loop ; DRUMS ; music
fill fills => fill ; DRUMS ; music
perc percs percussion shaker shakers tambourine tamb conga congas bongo bongos cowbell triangle woodblock timbale clave claves => percussion ; PERCUSSION ; music ; inst
# ---- music: instruments ----------------------------------------------------------
bass basses bassline sub subbass reese => bass ; BASS ; music ; inst
synth synths synthesizer => synth ; SYNTH ; music ; inst
pad pads => pad ; SYNTH ; music ; inst
lead leads => lead ; SYNTH ; music ; inst
pluck plucks => pluck ; SYNTH ; music ; inst
arp arps arpeggio arpeggios => arp ; SYNTH ; music ; inst
chord chords => chords ; ; music
melody melodies melodic => melody ; ; music
keys key piano pianos rhodes epiano organ organs => keys ; KEYS ; music ; inst
guitar guitars gtr acoustic electricguitar => guitar ; GUITAR ; music ; inst
strings string violin violins viola cello cellos orchestra orchestral => strings ; STRINGS ; music ; inst
brass horn horns trumpet trumpets trombone tuba => brass ; BRASS ; music ; inst
flute flutes woodwind woodwinds clarinet sax saxophone oboe => woodwind ; WOODWIND ; music ; inst
bell bells chime chimes glockenspiel celesta marimba vibraphone xylophone => bells ; BELLS ; ; inst
choir vox vocal vocals vocalchop chop chops acapella => vocals ; VOCALS ; music ; inst
# ---- musical / tonal sound design ---------------------------------------------------
riser risers rise uplifter buildup => riser ; DESIGNED ; sfx
downlifter downer downsweep drop drops => downlifter ; DESIGNED ; sfx
impact impacts boom booms hitfx slam slams => impact ; IMPACTS ; sfx
drone drones => drone ; DESIGNED ; tonal_sfx ; tonal
tonal tone tones pitched note notes => tonal ; ; tonal_sfx ; tonal
texture textures => texture ; DESIGNED ; sfx
transition transitions => transition ; DESIGNED ; sfx
sweep sweeps => sweep ; DESIGNED ; sfx
reverse reversed rev => reverse ; ; ;
glitch glitches stutter => glitch ; DESIGNED ; sfx
braam braams brams => braam ; DESIGNED ; tonal_sfx ; tonal
pulse pulses => pulse ; DESIGNED ; sfx
tension suspense => tension ; ; ;
sfx fx soundfx soundeffect soundeffects effects effect => sfx ; ; sfx
designed sounddesign => designed ; DESIGNED ; sfx
cinematic trailer => cinematic ; ; ;
# ---- ambience ----------------------------------------------------------------------
ambience ambiences ambient ambiance amb atmos atmosphere atmospheres roomtone room-tone bg background backgrounds environment => ambience ; AMBIENCE ; ambience ; amb
city urban traffic street streets downtown => city ; AMBIENCE ; ;
forest jungle woods => forest ; AMBIENCE ; ;
crowd crowds walla audience applause cheer cheering => crowd ; CROWDS ; sfx
office => office ; ; ;
interior indoor inside => interior ; ; ;
exterior outdoor outside => exterior ; ; ;
night => night ; ; ;
# ---- weather & nature -----------------------------------------------------------------
rain raindrops drizzle downpour => rain ; RAIN ; sfx
wind windy gust gusts breeze wthr => wind ; WEATHER ; sfx
thunder lightning storm storms => thunder ; WEATHER ; sfx
water watr liquid splash splashes drip drips dripping pour stream river ocean wave waves sea lake bubbles bubble => water ; WATER ; sfx
fire fires flame flames burn burning crackle crackling => fire ; FIRE ; sfx
bird birds birdsong chirp chirps tweet => birds ; BIRDS ; sfx
animal animals anml dog dogs cat cats horse horses cow sheep pig wolf lion => animals ; ANIMALS ; sfx
insect insects crickets cicada cicadas bee bees fly flies => insects ; ANIMALS ; sfx
creature creatures monster monsters growl growls roar roars beast => creature ; CREATURES ; sfx
# ---- foley ---------------------------------------------------------------------------
foley foly => foley ; FOLEY ; sfx
footstep footsteps steps step feet walk walking walks run running jog jogging stomp stomps sneaker heels boots shoe shoes => footsteps ; FOOTSTEPS ; sfx
rustle rustles rustling rustl => rustle ; FOLEY ; sfx
cloth clothes clothing fabric jacket cloth-movement => cloth ; CLOTH ; sfx
movement move moves handling grab grabs => movement ; MOVEMENT ; sfx
leather => leather ; LEATHER ; sfx
paper papers cardboard page pages => paper ; PAPER ; sfx
plastic => plastic ; PLASTIC ; sfx
gravel dirt sand mud => dirt ; DIRT & SAND ; sfx
grass leaves leaf bush bushes vegetation branch branches twig twigs => vegetation ; VEGETATION ; sfx
snow => snow ; SNOW ; sfx
ice => ice ; ICE ; sfx
wood wooden => wood ; WOOD ; sfx
metal metallic metl clang clank => metal ; METAL ; sfx
glass glas shatter shatters => glass ; GLASS ; sfx
stone rock rocks concrete => rock ; ROCKS ; sfx
door doors knock knocks creak creaks hinge => door ; DOORS ; sfx
drawer drawers cabinet => drawer ; DRAWERS ; sfx
window windows => window ; WINDOWS ; sfx
chain chains => chains ; CHAINS ; sfx
rope ropes => rope ; ROPE ; sfx
food eat eating chew chewing drink drinking cook cooking kitchen cutlery => food ; FOOD & DRINK ; sfx
tool tools hammer drill saw screwdriver => tools ; TOOLS ; sfx
# ---- action ---------------------------------------------------------------------------
whoosh whooshes swoosh swooshes swish swishes swipe whsh woosh pass-by passby flyby => whoosh ; SWOOSHES ; sfx
punch punches kick-hit body bodyfall fight fighting => fight ; FIGHT ; sfx
gun guns gunshot gunshots shot-gun rifle pistol shotgun firearm => guns ; GUNS ; sfx
bullet bullets ricochet => bullets ; BULLETS ; sfx
explosion explosions explode blast blasts expl detonation => explosion ; EXPLOSIONS ; sfx
debris destruction destroy smash crash-debris break-wood => destruction ; DESTRUCTION ; sfx
sword swords blade blades knife knives weapon weapons => weapons ; WEAPONS ; sfx
magic spell spells fantasy sparkle sparkles shimmer => magic ; MAGIC ; sfx
scifi sci-fi laser lasers futuristic => sci-fi ; SCIFI ; sfx
robot robots servo servos => robot ; ROBOTS ; sfx
# ---- machines & vehicles ------------------------------------------------------------------
car cars vehicle vehicles truck engine engines motor motors traffic-car => vehicles ; VEHICLES ; sfx
train trains => train ; TRAINS ; sfx
plane airplane aircraft jet helicopter => aircraft ; AIRCRAFT ; sfx
boat boats ship => boat ; BOATS ; sfx
machine machines machinery mechanical mechanism gear gears => machines ; MACHINES ; sfx
electric electricity electrical buzz hum zap spark sparks => electricity ; ELECTRICITY ; sfx
alarm alarms siren sirens => alarm ; ALARMS ; sfx
phone phones telephone ring ringtone => phone ; COMMUNICATIONS ; sfx
clock clocks tick ticking => clock ; CLOCKS ; sfx
# ---- interface ------------------------------------------------------------------------
ui interface button buttons click clicks menu-click notification notifications beep beeps blip blips => ui ; USER INTERFACE ; sfx
game games gaming arcade retro coin powerup pickup => game ; GAMES ; sfx
cartoon toon comedy => cartoon ; CARTOON ; sfx
# ---- voice ----------------------------------------------------------------------------
voice voices dialog dialogue speech talk talking breath breaths breathing scream screams shout laugh laughs => voice ; VOICES ; voice
human humans body-sound => human ; HUMAN ; sfx
# ---- descriptors ----------------------------------------------------------------------
dark => dark ; ; ;
bright => bright ; ; ;
soft gentle => soft ; ; ;
hard heavy => heavy ; ; ;
big huge massive large => big ; ; ;
small tiny little => small ; ; ;
short => short ; ; ;
long => long ; ; ;
distant far => distant ; ; ;
close near => close ; ; ;
slow => slow ; ; ;
fast quick => fast ; ; ;
epic => epic ; ; ;
horror scary creepy eerie spooky => horror ; ; ;
happy uplifting => happy ; ; ;
sad melancholy => sad ; ; ;
calm chill relaxing => calm ; ; ;
aggressive angry => aggressive ; ; ;
vintage lofi lo-fi tape analog => lo-fi ; ; ;
"#;

#[derive(Debug, Clone, Default)]
pub struct Entry {
    pub tag: String,
    pub category: Option<String>,
    pub domain: Option<String>,
    pub flags: Vec<String>,
}

pub struct Vocab {
    pub words: HashMap<String, Entry>,
    /// canonical tag -> all words that map to it (for query expansion)
    pub synonyms: HashMap<String, Vec<String>>,
}

pub fn vocab() -> &'static Vocab {
    static V: OnceLock<Vocab> = OnceLock::new();
    V.get_or_init(|| {
        let mut words = HashMap::new();
        let mut synonyms: HashMap<String, Vec<String>> = HashMap::new();
        for line in VOCAB.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((lhs, rhs)) = line.split_once("=>") else { continue };
            let parts: Vec<&str> = rhs.split(';').map(str::trim).collect();
            let opt = |i: usize| parts.get(i).filter(|s| !s.is_empty()).map(|s| s.to_string());
            let e = Entry {
                tag: parts[0].to_string(),
                category: opt(1),
                domain: opt(2),
                flags: parts.get(3).map(|s| s.split_whitespace().map(String::from).collect()).unwrap_or_default(),
            };
            for w in lhs.split_whitespace() {
                let w = w.to_lowercase();
                synonyms.entry(e.tag.clone()).or_default().push(w.clone());
                // First definition wins so specific lines above override.
                words.entry(w).or_insert_with(|| e.clone());
            }
        }
        Vocab { words, synonyms }
    })
}

/// Split names like "FOLYCloth_Rustle-Jacket02" into lowercase words,
/// separating CamelCase and letters from digits.
pub fn tokenize(s: &str) -> Vec<String> {
    let mut out = vec![];
    for raw in s.split(|c: char| !c.is_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let chars: Vec<char> = raw.chars().collect();
        let mut cur = String::new();
        for i in 0..chars.len() {
            let c = chars[i];
            if i > 0 {
                let p = chars[i - 1];
                let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
                let boundary = (p.is_lowercase() && c.is_uppercase())
                    || (p.is_uppercase() && c.is_uppercase() && next_lower)
                    || (p.is_alphabetic() && c.is_ascii_digit())
                    || (p.is_ascii_digit() && c.is_alphabetic());
                if boundary && !cur.is_empty() {
                    out.push(std::mem::take(&mut cur).to_lowercase());
                }
            }
            cur.push(c);
        }
        if !cur.is_empty() {
            out.push(cur.to_lowercase());
        }
    }
    out
}

/// Look a word up, trying simple plural / -ing stems.
pub fn lookup(word: &str) -> Option<&'static Entry> {
    let v = vocab();
    let w = word.to_lowercase();
    if let Some(e) = v.words.get(&w) {
        return Some(e);
    }
    for (suf, rep) in [("ies", "y"), ("es", ""), ("s", ""), ("ing", ""), ("ing", "e"), ("ed", "")] {
        if let Some(stem) = w.strip_suffix(suf) {
            if stem.len() >= 3 {
                if let Some(e) = v.words.get(&format!("{stem}{rep}")) {
                    return Some(e);
                }
            }
        }
    }
    None
}

/// Canonical form for a user-supplied tag.
pub fn canon_tag(t: &str) -> String {
    let t = t.trim().to_lowercase();
    if let Some(e) = lookup(&t.replace([' ', '-', '_'], "")) {
        return e.tag.clone();
    }
    lookup(&t).map(|e| e.tag.clone()).unwrap_or(t)
}

/// Every surface form for a word, for query expansion.
pub fn expand(word: &str) -> Vec<String> {
    let mut out = vec![word.to_lowercase()];
    if let Some(e) = lookup(word) {
        out.push(e.tag.clone());
        if let Some(syn) = vocab().synonyms.get(&e.tag) {
            // Only full words are useful in FTS; skip 2-letter abbreviations.
            out.extend(syn.iter().filter(|s| s.len() > 2).cloned());
        }
    }
    out.sort();
    out.dedup();
    out
}

pub const DOMAINS: &[&str] = &["music", "sfx", "tonal_sfx", "ambience", "voice"];

pub fn domain_alias(s: &str) -> Option<&'static str> {
    Some(match s.to_lowercase().replace(['-', ' '], "_").as_str() {
        "music" | "mus" | "bgm" => "music",
        "sfx" | "fx" | "effects" => "sfx",
        "tonal" | "tonal_sfx" | "tonalsfx" | "tonal_fx" => "tonal_sfx",
        "amb" | "ambience" | "ambient" | "atmos" => "ambience",
        "voice" | "vox" | "dialog" | "dialogue" => "voice",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tok() {
        assert_eq!(tokenize("FOLYCloth_Rustle-Jacket02"), ["foly", "cloth", "rustle", "jacket", "02"]);
        assert_eq!(lookup("rustling").unwrap().tag, "rustle");
        assert_eq!(lookup("HiHats").unwrap().tag, "hi-hat");
        assert_eq!(canon_tag("Hi Hat"), "hi-hat");
        assert!(expand("hihat").contains(&"hi-hat".to_string()));
    }
}
