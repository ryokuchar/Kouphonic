use crate::{Error, Result};

/// Values are the conventional Windows speaker-mask bits, never channel counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Speaker {
    Fl = 1,
    Fr = 2,
    Fc = 4,
    Lfe = 8,
    Bl = 16,
    Br = 32,
    Bc = 256,
    Sl = 512,
    Sr = 1024,
    Flc = 64,
    Frc = 128,
    Tc = 2048,
    Tfl = 4096,
    Tfc = 8192,
    Tfr = 16384,
    Tbl = 32768,
    Tbc = 65536,
    Tbr = 131072,
}

pub const MAX_CHANNELS: usize = 18;
pub type ChannelMask = u32;
pub const KNOWN_SPEAKER_MASK: u32 = (1 << MAX_CHANNELS) - 1;

const ORDER: [Speaker; MAX_CHANNELS] = [
    Speaker::Fl,
    Speaker::Fr,
    Speaker::Fc,
    Speaker::Lfe,
    Speaker::Bl,
    Speaker::Br,
    Speaker::Flc,
    Speaker::Frc,
    Speaker::Bc,
    Speaker::Sl,
    Speaker::Sr,
    Speaker::Tc,
    Speaker::Tfl,
    Speaker::Tfc,
    Speaker::Tfr,
    Speaker::Tbl,
    Speaker::Tbc,
    Speaker::Tbr,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conventional {
    Mono,
    Stereo,
    TwoOne,
    ThreeZero,
    ThreeOne,
    QuadBack,
    QuadSide,
    FourOneBack,
    FourOneSide,
    FiveZeroBack,
    FiveZeroSide,
    FiveOneBack,
    FiveOneSide,
    SixOne,
    SevenOne,
}

impl Conventional {
    pub const ALL: [Self; 15] = [
        Self::Mono,
        Self::Stereo,
        Self::TwoOne,
        Self::ThreeZero,
        Self::ThreeOne,
        Self::QuadBack,
        Self::QuadSide,
        Self::FourOneBack,
        Self::FourOneSide,
        Self::FiveZeroBack,
        Self::FiveZeroSide,
        Self::FiveOneBack,
        Self::FiveOneSide,
        Self::SixOne,
        Self::SevenOne,
    ];
    pub const fn mask(self) -> u32 {
        match self {
            Self::Mono => 4,
            Self::Stereo => 3,
            Self::TwoOne => 11,
            Self::ThreeZero => 7,
            Self::ThreeOne => 15,
            Self::QuadBack => 51,
            Self::QuadSide => 1539,
            Self::FourOneBack => 59,
            Self::FourOneSide => 1547,
            Self::FiveZeroBack => 55,
            Self::FiveZeroSide => 1543,
            Self::FiveOneBack => 63,
            Self::FiveOneSide => 1551,
            Self::SixOne => 1807,
            Self::SevenOne => 1599,
        }
    }
    pub fn layout(self) -> Layout {
        Layout::from_mask(self.mask()).expect("constant conventional mask")
    }
}

/// Exact admitted speaker set plus explicit order; duplicate/unknown sets rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    speakers: [Speaker; MAX_CHANNELS],
    len: u8,
    mask: u32,
}

impl Layout {
    pub fn new(ordered: &[Speaker]) -> Result<Self> {
        if ordered.is_empty() || ordered.len() > MAX_CHANNELS {
            return Err(Error::Layout);
        }
        let mut mask = 0;
        let mut speakers = [Speaker::Fl; MAX_CHANNELS];
        for (i, &speaker) in ordered.iter().enumerate() {
            if mask & speaker as u32 != 0 {
                return Err(Error::Layout);
            }
            mask |= speaker as u32;
            speakers[i] = speaker;
        }
        if mask == 0 || mask & !KNOWN_SPEAKER_MASK != 0 {
            return Err(Error::Layout);
        }
        Ok(Self {
            speakers,
            len: ordered.len() as u8,
            mask,
        })
    }
    pub fn from_mask(mask: u32) -> Result<Self> {
        if mask == 0 || mask & !KNOWN_SPEAKER_MASK != 0 {
            return Err(Error::Layout);
        }
        let mut ordered = [Speaker::Fl; MAX_CHANNELS];
        let mut len = 0;
        for speaker in ORDER {
            if mask & speaker as u32 != 0 {
                ordered[len] = speaker;
                len += 1;
            }
        }
        Self::new(&ordered[..len])
    }
    /// Explicit mask/order disagreement is rejected, rather than repaired by count.
    pub fn with_mask(ordered: &[Speaker], mask: u32) -> Result<Self> {
        let layout = Self::new(ordered)?;
        if layout.mask != mask {
            return Err(Error::Layout);
        }
        Ok(layout)
    }
    pub fn speakers(&self) -> &[Speaker] {
        &self.speakers[..self.len as usize]
    }
    pub fn channels(self) -> usize {
        self.len as usize
    }
    pub fn mask(self) -> u32 {
        self.mask
    }
    pub fn index(self, speaker: Speaker) -> Option<usize> {
        self.speakers().iter().position(|&s| s == speaker)
    }
    pub fn same_set(self, other: Self) -> bool {
        self.mask == other.mask
    }
    pub fn contains(self, other: Self) -> bool {
        self.mask & other.mask == other.mask
    }
}
