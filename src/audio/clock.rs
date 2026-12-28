#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct MusicalTime {
    pub bar: u32,
    pub beat: u32,
    pub sixteenth: u32,
    pub tick: u32,
    pub total_beats: f64,
    pub seconds: f64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TimeDisplayFormat {
    #[default]
    Bst,
    MsCs,
}

impl TimeDisplayFormat {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Bst => "bst",
            Self::MsCs => "mscs",
        }
    }

    pub fn from_setting(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "mscs" | "m:s:cs" => Self::MsCs,
            _ => Self::Bst,
        }
    }
}

impl MusicalTime {
    /// Formatted as "BAR : BEAT : 16TH" (e.g. "001 : 02 : 03")
    pub fn format_bar_beat(&self) -> String {
        format!("{:03} : {:02} : {:02}", self.bar, self.beat, self.sixteenth)
    }

    /// Formatted as "B:S:T" (Bars : Steps/Sixteenths : Ticks)
    pub fn format_b_s_t(&self) -> String {
        let step = (self.beat.saturating_sub(1)) * 4 + self.sixteenth;
        format!("{:03}:{:02}:{:03}", self.bar, step, self.tick)
    }

    /// Formatted as "M:S:CS" (Minutes : Seconds : Centiseconds)
    pub fn format_m_s_cs(&self) -> String {
        let total_seconds = self.seconds.max(0.0);
        let mins = (total_seconds / 60.0).floor() as u32;
        let secs = (total_seconds % 60.0).floor() as u32;
        let centis = ((total_seconds % 1.0) * 100.0).floor() as u32;
        format!("{:02}:{:02}:{:02}", mins, secs, centis)
    }

    /// Formatted as standard timecode "MM:SS.mmm"
    pub fn format_timecode(&self) -> String {
        let total_seconds = self.seconds.max(0.0);
        let mins = (total_seconds / 60.0).floor() as u32;
        let secs = (total_seconds % 60.0).floor() as u32;
        let millis = ((total_seconds % 1.0) * 1000.0).floor() as u32;
        format!("{:02}:{:02}.{:03}", mins, secs, millis)
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct TransportClock {
    pub sample_rate: f64,
    pub bpm: f64,
    pub time_sig_num: u32,
    pub time_sig_den: u32,
    pub ppq: u32, // Pulses per quarter note (ticks resolution, e.g. 960)
}

impl TransportClock {
    pub fn new(sample_rate: f64, bpm: f64, time_sig_num: u32, time_sig_den: u32) -> Self {
        Self {
            sample_rate: sample_rate.max(8000.0),
            bpm: bpm.clamp(20.0, 400.0),
            time_sig_num: time_sig_num.max(1),
            time_sig_den: time_sig_den.max(1),
            ppq: 960,
        }
    }

    /// Frames (samples) per quarter-note beat
    #[inline]
    pub fn frames_per_beat(&self) -> f64 {
        (60.0 / self.bpm) * self.sample_rate
    }

    /// Frames per measure (bar)
    #[inline]
    pub fn frames_per_bar(&self) -> f64 {
        self.frames_per_beat() * self.time_sig_num as f64
    }

    /// Convert raw sample frame counter into sample-accurate musical time
    pub fn frame_to_musical_time(&self, frame: usize) -> MusicalTime {
        let seconds = frame as f64 / self.sample_rate;
        let frames_beat = self.frames_per_beat();
        let total_beats = frame as f64 / frames_beat;

        let beats_per_bar = self.time_sig_num as f64;
        let current_bar = (total_beats / beats_per_bar).floor() as u32 + 1;
        let beat_in_bar = (total_beats % beats_per_bar).floor() as u32 + 1;

        let fraction_of_beat = total_beats.fract();
        let sixteenth = (fraction_of_beat * 4.0).floor() as u32 + 1;
        let tick = ((fraction_of_beat * 4.0).fract() * (self.ppq as f64 / 4.0)).floor() as u32;

        MusicalTime {
            bar: current_bar,
            beat: beat_in_bar,
            sixteenth,
            tick,
            total_beats,
            seconds,
        }
    }

    /// Convert a Bar and Beat position into sample frame index
    #[allow(dead_code)]
    pub fn musical_time_to_frame(&self, bar: u32, beat: u32) -> usize {
        let b = (bar.saturating_sub(1)) as f64;
        let bt = (beat.saturating_sub(1)) as f64;
        let total_beats = b * self.time_sig_num as f64 + bt;
        (total_beats * self.frames_per_beat()).round() as usize
    }
}
