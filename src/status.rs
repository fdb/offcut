//! Decoded status replies.

/// Reply to `60`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Machine {
    pub activity: u8,
    pub flags: u8,
}

impl Machine {
    pub fn parse(body: &[u8]) -> Option<Self> {
        (body.len() >= 3 && body[0] == 0x60).then(|| Self {
            activity: body[1],
            flags: body[2],
        })
    }
    pub fn idle(self) -> bool {
        self.activity == 0x68
    }
    /// The operator stopped the job on the machine.
    pub fn stopped(self) -> bool {
        self.activity & 0x04 != 0
    }
    pub fn loaded(self) -> bool {
        self.flags & 0x01 != 0
    }
    pub fn go_pressed(self) -> bool {
        self.flags & 0x10 != 0
    }
}

/// Reply to `73`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Panel {
    pub lights: u8,
    pub buttons: u8,
    /// `02` while a stroke is drawn and `03` otherwise, in all captures.
    pub tool_down: bool,
    /// Strokes that wait. The one being drawn is not counted.
    pub strokes_left: u8,
}

impl Panel {
    pub fn parse(body: &[u8]) -> Option<Self> {
        (body.len() >= 6 && body[0] == 0x73).then(|| Self {
            lights: body[1],
            buttons: body[3],
            tool_down: body[4] == 0x02,
            strokes_left: body[5],
        })
    }
    /// Strokes the machine has not finished.
    pub fn unfinished(self) -> usize {
        self.strokes_left as usize + usize::from(self.tool_down)
    }
    /// Set after a refused command, but also on a machine that was just switched on.
    pub fn fault(self) -> bool {
        self.lights & 0x80 != 0
    }
}

/// Reply to an `ee` query.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Feed {
    pub moving: bool,
    pub inches: f32,
}

impl Feed {
    pub fn parse(body: &[u8]) -> Option<Self> {
        (body.len() >= 6 && body[0] == 0xee).then(|| Self {
            moving: body[1] != 0,
            inches: f32::from_be_bytes(body[2..6].try_into().unwrap()),
        })
    }
}
