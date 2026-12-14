/// Paper and ink presets for RGBA rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaperTheme {
    /// 宣纸白 `#FAF9F5`.
    #[default]
    XuanWhite,
    /// 护眼米 `#F7F3E9`.
    EyeCareBeige,
    /// 羊皮暖 `#F2E7D3`.
    WarmParchment,
    /// 暗夜松烟 `#141517`.
    PineSootNight,
}

impl PaperTheme {
    /// Return the opaque paper and ink colors, in RGBA byte order.
    pub fn colors(self) -> ([u8; 4], [u8; 4]) {
        match self {
            Self::XuanWhite => ([250, 249, 245, 255], [26, 25, 23, 255]),
            Self::EyeCareBeige => ([247, 243, 233, 255], [42, 37, 29, 255]),
            Self::WarmParchment => ([242, 231, 211, 255], [49, 36, 25, 255]),
            Self::PineSootNight => ([20, 21, 23, 255], [224, 221, 213, 255]),
        }
    }
}
