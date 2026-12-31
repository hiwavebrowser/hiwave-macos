//! Minimal, strongly-typed AArch64 (ARM64) instruction assembler with label/branch patching.
//!
//! Pure safe Rust (emits `Vec<u32>` instruction words).

/// 64-bit general-purpose register (`X0..X30`, `XZR/SP = 31`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XReg(pub u8);

/// 32-bit general-purpose register (`W0..W30`, `WZR/WSP = 31`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WReg(pub u8);

/// 64-bit floating-point register (`D0..D31`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DReg(pub u8);

impl XReg {
    pub const fn w(self) -> WReg {
        WReg(self.0)
    }
}

impl WReg {
    pub const fn x(self) -> XReg {
        XReg(self.0)
    }
}

pub const X0: XReg = XReg(0);
pub const X1: XReg = XReg(1);
pub const X2: XReg = XReg(2);
pub const X3: XReg = XReg(3);
pub const X4: XReg = XReg(4);
pub const X5: XReg = XReg(5);
pub const X6: XReg = XReg(6);
pub const X7: XReg = XReg(7);
pub const X8: XReg = XReg(8);
pub const X9: XReg = XReg(9);
pub const X10: XReg = XReg(10);
pub const X11: XReg = XReg(11);
pub const X12: XReg = XReg(12);
pub const X13: XReg = XReg(13);
pub const X14: XReg = XReg(14);
pub const X15: XReg = XReg(15);
pub const X16: XReg = XReg(16);
pub const X17: XReg = XReg(17);
pub const X19: XReg = XReg(19);
pub const X20: XReg = XReg(20);
pub const X21: XReg = XReg(21);
pub const X22: XReg = XReg(22);
pub const X23: XReg = XReg(23);
pub const X24: XReg = XReg(24);
pub const X25: XReg = XReg(25);
pub const X26: XReg = XReg(26);
pub const X27: XReg = XReg(27);
pub const X28: XReg = XReg(28);
pub const FP: XReg = XReg(29);
pub const LR: XReg = XReg(30);
pub const SP: XReg = XReg(31);
pub const XZR: XReg = XReg(31);

pub const W0: WReg = WReg(0);
pub const W1: WReg = WReg(1);
pub const W2: WReg = WReg(2);
pub const W3: WReg = WReg(3);
pub const W4: WReg = WReg(4);
pub const W5: WReg = WReg(5);
pub const W6: WReg = WReg(6);
pub const W7: WReg = WReg(7);
pub const W8: WReg = WReg(8);
pub const W9: WReg = WReg(9);
pub const W10: WReg = WReg(10);
pub const W11: WReg = WReg(11);
pub const W12: WReg = WReg(12);
pub const W13: WReg = WReg(13);
pub const W14: WReg = WReg(14);
pub const W15: WReg = WReg(15);
pub const WZR: WReg = WReg(31);

pub const D0: DReg = DReg(0);
pub const D1: DReg = DReg(1);
pub const D2: DReg = DReg(2);

/// AArch64 condition codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Cond {
    Eq = 0b0000,
    Ne = 0b0001,
    Hs = 0b0010, // unsigned >= (also CS)
    Lo = 0b0011, // unsigned <  (also CC)
    Mi = 0b0100, // negative / FP less than
    Pl = 0b0101, // positive or zero / FP >= or unordered
    Vs = 0b0110, // overflow / FP unordered (NaN)
    Vc = 0b0111, // no overflow / FP ordered
    Hi = 0b1000, // unsigned > / FP > or unordered
    Ls = 0b1001, // unsigned <= / FP <=
    Ge = 0b1010, // signed >= / FP >=
    Lt = 0b1011, // signed < / FP < or unordered
    Gt = 0b1100, // signed > / FP >
    Le = 0b1101, // signed <= / FP <= or unordered
}

/// Label handle for forward and backward branches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Label(usize);

#[derive(Clone, Copy, Debug)]
enum FixupKind {
    B,
    BCond(Cond),
    CbzW(WReg),
    CbnzW(WReg),
    CbzX(XReg),
    CbnzX(XReg),
}

struct Fixup {
    at: usize,
    target: Label,
    kind: FixupKind,
}

#[derive(Default)]
pub struct Asm {
    code: Vec<u32>,
    labels: Vec<Option<usize>>,
    fixups: Vec<Fixup>,
}

impl Asm {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current instruction offset (in 32-bit words).
    pub fn pos(&self) -> usize {
        self.code.len()
    }

    /// Current byte offset.
    pub fn byte_pos(&self) -> usize {
        self.code.len() * 4
    }

    #[inline]
    pub fn emit(&mut self, word: u32) {
        self.code.push(word);
    }

    pub fn label(&mut self) -> Label {
        let id = self.labels.len();
        self.labels.push(None);
        Label(id)
    }

    pub fn bind(&mut self, label: Label) {
        debug_assert!(self.labels[label.0].is_none(), "label bound twice");
        self.labels[label.0] = Some(self.code.len());
    }

    /// Resolves all branch fixups and returns the assembled machine code words.
    pub fn finish(mut self) -> Result<Vec<u32>, &'static str> {
        for f in &self.fixups {
            let Some(target_pos) = self.labels[f.target.0] else {
                return Err("unbound label");
            };
            let rel = target_pos as isize - f.at as isize;
            let word = match f.kind {
                FixupKind::B => {
                    if !(-(1 << 25)..(1 << 25)).contains(&rel) {
                        return Err("branch target out of imm26 range");
                    }
                    0x1400_0000 | ((rel as u32) & 0x03FF_FFFF)
                }
                FixupKind::BCond(cond) => {
                    if !(-(1 << 18)..(1 << 18)).contains(&rel) {
                        return Err("conditional branch out of imm19 range");
                    }
                    0x5400_0000 | (((rel as u32) & 0x7_FFFF) << 5) | (cond as u32)
                }
                FixupKind::CbzW(r) => {
                    if !(-(1 << 18)..(1 << 18)).contains(&rel) {
                        return Err("cbz out of imm19 range");
                    }
                    0x3400_0000 | (((rel as u32) & 0x7_FFFF) << 5) | u32::from(r.0)
                }
                FixupKind::CbnzW(r) => {
                    if !(-(1 << 18)..(1 << 18)).contains(&rel) {
                        return Err("cbnz out of imm19 range");
                    }
                    0x3500_0000 | (((rel as u32) & 0x7_FFFF) << 5) | u32::from(r.0)
                }
                FixupKind::CbzX(r) => {
                    if !(-(1 << 18)..(1 << 18)).contains(&rel) {
                        return Err("cbz out of imm19 range");
                    }
                    0xB400_0000 | (((rel as u32) & 0x7_FFFF) << 5) | u32::from(r.0)
                }
                FixupKind::CbnzX(r) => {
                    if !(-(1 << 18)..(1 << 18)).contains(&rel) {
                        return Err("cbnz out of imm19 range");
                    }
                    0xB500_0000 | (((rel as u32) & 0x7_FFFF) << 5) | u32::from(r.0)
                }
            };
            self.code[f.at] = word;
        }
        Ok(self.code)
    }

    // ---- Control flow ----

    pub fn b(&mut self, target: Label) {
        let at = self.code.len();
        self.emit(0x1400_0000);
        self.fixups.push(Fixup { at, target, kind: FixupKind::B });
    }

    pub fn b_cond(&mut self, cond: Cond, target: Label) {
        let at = self.code.len();
        self.emit(0x5400_0000);
        self.fixups.push(Fixup { at, target, kind: FixupKind::BCond(cond) });
    }

    pub fn cbz_w(&mut self, r: WReg, target: Label) {
        let at = self.code.len();
        self.emit(0x3400_0000);
        self.fixups.push(Fixup { at, target, kind: FixupKind::CbzW(r) });
    }

    pub fn cbnz_w(&mut self, r: WReg, target: Label) {
        let at = self.code.len();
        self.emit(0x3500_0000);
        self.fixups.push(Fixup { at, target, kind: FixupKind::CbnzW(r) });
    }

    pub fn cbz_x(&mut self, r: XReg, target: Label) {
        let at = self.code.len();
        self.emit(0xB400_0000);
        self.fixups.push(Fixup { at, target, kind: FixupKind::CbzX(r) });
    }

    pub fn cbnz_x(&mut self, r: XReg, target: Label) {
        let at = self.code.len();
        self.emit(0xB500_0000);
        self.fixups.push(Fixup { at, target, kind: FixupKind::CbnzX(r) });
    }

    pub fn br(&mut self, rn: XReg) {
        self.emit(0xD61F_0000 | (u32::from(rn.0) << 5));
    }

    pub fn blr(&mut self, rn: XReg) {
        self.emit(0xD63F_0000 | (u32::from(rn.0) << 5));
    }

    pub fn ret(&mut self) {
        self.emit(0xD65F_03C0);
    }

    // ---- Moves & immediates ----

    pub fn mov_x(&mut self, rd: XReg, rm: XReg) {
        if rd == SP || rm == SP {
            self.add_x_imm(rd, rm, 0);
        } else {
            self.orr_x(rd, XZR, rm);
        }
    }

    pub fn mov_w(&mut self, rd: WReg, rm: WReg) {
        self.orr_w(rd, WZR, rm);
    }

    pub fn movz_x(&mut self, rd: XReg, imm16: u16, shift: u8) {
        debug_assert!(shift % 16 == 0 && shift < 64);
        let hw = u32::from(shift / 16);
        self.emit(0xD280_0000 | (hw << 21) | (u32::from(imm16) << 5) | u32::from(rd.0));
    }

    pub fn movk_x(&mut self, rd: XReg, imm16: u16, shift: u8) {
        debug_assert!(shift % 16 == 0 && shift < 64);
        let hw = u32::from(shift / 16);
        self.emit(0xF280_0000 | (hw << 21) | (u32::from(imm16) << 5) | u32::from(rd.0));
    }

    pub fn movz_w(&mut self, rd: WReg, imm16: u16, shift: u8) {
        debug_assert!(shift == 0 || shift == 16);
        let hw = u32::from(shift / 16);
        self.emit(0x5280_0000 | (hw << 21) | (u32::from(imm16) << 5) | u32::from(rd.0));
    }

    pub fn movk_w(&mut self, rd: WReg, imm16: u16, shift: u8) {
        debug_assert!(shift == 0 || shift == 16);
        let hw = u32::from(shift / 16);
        self.emit(0x7280_0000 | (hw << 21) | (u32::from(imm16) << 5) | u32::from(rd.0));
    }

    /// Loads any 32-bit value into `rd` (zero-extended to 64 bits).
    pub fn mov_imm32(&mut self, rd: WReg, val: u32) {
        let lo = (val & 0xFFFF) as u16;
        let hi = (val >> 16) as u16;
        self.movz_w(rd, lo, 0);
        if hi != 0 {
            self.movk_w(rd, hi, 16);
        }
    }

    /// Loads any 64-bit value into `rd` using minimal `MOVZ` + `MOVK` sequence.
    pub fn mov_imm64(&mut self, rd: XReg, val: u64) {
        let chunks = [
            (val & 0xFFFF) as u16,
            ((val >> 16) & 0xFFFF) as u16,
            ((val >> 32) & 0xFFFF) as u16,
            ((val >> 48) & 0xFFFF) as u16,
        ];
        let mut started = false;
        for (i, &c) in chunks.iter().enumerate() {
            if c != 0 {
                if !started {
                    self.movz_x(rd, c, (i * 16) as u8);
                    started = true;
                } else {
                    self.movk_x(rd, c, (i * 16) as u8);
                }
            }
        }
        if !started {
            self.movz_x(rd, 0, 0);
        }
    }

    // ---- 64-bit integer arithmetic & bitwise ----

    pub fn add_x(&mut self, rd: XReg, rn: XReg, rm: XReg) {
        self.emit(0x8B00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn add_x_lsl(&mut self, rd: XReg, rn: XReg, rm: XReg, shift: u8) {
        debug_assert!(shift < 64);
        self.emit(
            0x8B00_0000
                | (u32::from(rm.0) << 16)
                | (u32::from(shift) << 10)
                | (u32::from(rn.0) << 5)
                | u32::from(rd.0),
        );
    }

    pub fn add_x_imm(&mut self, rd: XReg, rn: XReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0x9100_0000 | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn sub_x(&mut self, rd: XReg, rn: XReg, rm: XReg) {
        self.emit(0xCB00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn sub_x_imm(&mut self, rd: XReg, rn: XReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0xD100_0000 | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn subs_x_imm(&mut self, rd: XReg, rn: XReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0xF100_0000 | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn cmp_x(&mut self, rn: XReg, rm: XReg) {
        self.emit(0xEB00_001F | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5));
    }

    /// `CMP Xn, Wm, SXTW` — compares 64-bit `Xn` against sign-extended 32-bit `Wm`.
    pub fn cmp_x_sxtw(&mut self, rn: XReg, rm: WReg) {
        // SUBS XZR, Xn, Wm, SXTW (option = 0b110, shift = 0)
        self.emit(0xEB20_C01F | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5));
    }

    pub fn cmp_x_imm(&mut self, rn: XReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0xF100_001F | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5));
    }

    pub fn and_x(&mut self, rd: XReg, rn: XReg, rm: XReg) {
        self.emit(0x8A00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn orr_x(&mut self, rd: XReg, rn: XReg, rm: XReg) {
        self.emit(0xAA00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn eor_x(&mut self, rd: XReg, rn: XReg, rm: XReg) {
        self.emit(0xCA00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    /// `TST Xn, #0xFFFF_FFFF_0000_0000` (tests whether any of the upper 32 bits are set).
    /// Encoding: N=1, immr=32 (0x20), imms=31 (0x1F) -> ANDS XZR, Xn, #0xFFFF_FFFF_0000_0000.
    pub fn tst_x_hi32(&mut self, rn: XReg) {
        self.emit(0xF260_7C1F | (u32::from(rn.0) << 5));
    }

    /// `TST Xn, #0xFFFF_0000_0000_0000` (tests whether any of the upper 16 bits are set).
    /// Encoding: N=1, immr=16 (0x10), imms=15 (0x0F) -> ANDS XZR, Xn, #0xFFFF_0000_0000_0000.
    pub fn tst_x_hi16(&mut self, rn: XReg) {
        self.emit(0xF250_3C1F | (u32::from(rn.0) << 5));
    }

    /// `LSR Xd, Xn, #shift` (`1 <= shift <= 63`).
    pub fn lsr_x_imm(&mut self, rd: XReg, rn: XReg, shift: u8) {
        debug_assert!((1..64).contains(&shift));
        self.emit(0xD340_FC00 | (u32::from(shift) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    /// `UBFX Xd, Xn, #0, #48` (clears top 16 bits to extract 48-bit heap address).
    pub fn ubfx_x_48(&mut self, rd: XReg, rn: XReg) {
        // UBFM Xd, Xn, #0, #47 (N=1, immr=0, imms=47=0x2F)
        self.emit(0xD340_BC00 | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    /// `BFXIL Xd, Xn, #0, #32` / replace low 32 bits of `Xd` with low 32 bits of `Xn`.
    /// Wait: `BFI Xd, Xn, #0, #32` = `BFM Xd, Xn, #0, #31` (N=1, immr=0, imms=31=0x1F).
    pub fn bfi_x_lo32(&mut self, rd: XReg, rn: XReg) {
        self.emit(0xB340_7C00 | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    // ---- 32-bit integer arithmetic & bitwise ----

    pub fn adds_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x2B00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn adds_w_imm(&mut self, rd: WReg, rn: WReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0x3100_0000 | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn subs_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x6B00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn subs_w_imm(&mut self, rd: WReg, rn: WReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0x7100_0000 | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn add_w_imm(&mut self, rd: WReg, rn: WReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0x1100_0000 | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn sub_w_imm(&mut self, rd: WReg, rn: WReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0x5100_0000 | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    /// `SMULL Xd, Wn, Wm` (`SMADDL Xd, Wn, Wm, XZR`): signed 32x32 -> 64-bit product.
    pub fn smull(&mut self, rd: XReg, rn: WReg, rm: WReg) {
        self.emit(0x9B20_7C00 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn sdiv_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x1AC0_0C00 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    /// `MSUB Wd, Wn, Wm, Wa` (`Wa - Wn * Wm`), used for integer remainder `x - (x / y) * y`.
    pub fn msub_w(&mut self, rd: WReg, rn: WReg, rm: WReg, ra: WReg) {
        self.emit(
            0x1B00_8000
                | (u32::from(rm.0) << 16)
                | (u32::from(ra.0) << 10)
                | (u32::from(rn.0) << 5)
                | u32::from(rd.0),
        );
    }

    pub fn and_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x0A00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn orr_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x2A00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn eor_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x4A00_0000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn mvn_w(&mut self, rd: WReg, rm: WReg) {
        // ORN Wd, WZR, Wm
        self.emit(0x2A20_03E0 | (u32::from(rm.0) << 16) | u32::from(rd.0));
    }

    pub fn lslv_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x1AC0_2000 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn asrv_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x1AC0_2800 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn lsrv_w(&mut self, rd: WReg, rn: WReg, rm: WReg) {
        self.emit(0x1AC0_2400 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rd.0));
    }

    pub fn cmp_w(&mut self, rn: WReg, rm: WReg) {
        self.emit(0x6B00_001F | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5));
    }

    pub fn cmp_w_imm(&mut self, rn: WReg, imm12: u16) {
        debug_assert!(imm12 < 4096);
        self.emit(0x7100_001F | (u32::from(imm12) << 10) | (u32::from(rn.0) << 5));
    }

    /// `CSET Wd, cond` (`CSINC Wd, WZR, WZR, invert(cond)`).
    pub fn cset_w(&mut self, rd: WReg, cond: Cond) {
        let inv = (cond as u32) ^ 1;
        self.emit(0x1A9F_07E0 | (inv << 12) | u32::from(rd.0));
    }

    // ---- Floating point (f64) ----

    pub fn fmov_d_from_x(&mut self, dd: DReg, xn: XReg) {
        self.emit(0x9E67_0000 | (u32::from(xn.0) << 5) | u32::from(dd.0));
    }

    pub fn fmov_x_from_d(&mut self, xd: XReg, dn: DReg) {
        self.emit(0x9E66_0000 | (u32::from(dn.0) << 5) | u32::from(xd.0));
    }

    /// `SCVTF Dd, Wn` — signed int32 to f64.
    pub fn scvtf_d_from_w(&mut self, dd: DReg, wn: WReg) {
        self.emit(0x1E62_0000 | (u32::from(wn.0) << 5) | u32::from(dd.0));
    }

    /// `FCVTZS Xd, Dn` — f64 to signed 64-bit integer (truncating toward zero).
    pub fn fcvtzs_x_from_d(&mut self, xd: XReg, dn: DReg) {
        self.emit(0x9E78_0000 | (u32::from(dn.0) << 5) | u32::from(xd.0));
    }

    /// `UCVTF Dd, Wn` — unsigned 32-bit integer to f64.
    pub fn ucvtf_d_from_w(&mut self, dd: DReg, wn: WReg) {
        self.emit(0x1E63_0000 | (u32::from(wn.0) << 5) | u32::from(dd.0));
    }

    pub fn fadd_d(&mut self, dd: DReg, dn: DReg, dm: DReg) {
        self.emit(0x1E60_2800 | (u32::from(dm.0) << 16) | (u32::from(dn.0) << 5) | u32::from(dd.0));
    }

    pub fn fsub_d(&mut self, dd: DReg, dn: DReg, dm: DReg) {
        self.emit(0x1E60_3800 | (u32::from(dm.0) << 16) | (u32::from(dn.0) << 5) | u32::from(dd.0));
    }

    pub fn fmul_d(&mut self, dd: DReg, dn: DReg, dm: DReg) {
        self.emit(0x1E60_0800 | (u32::from(dm.0) << 16) | (u32::from(dn.0) << 5) | u32::from(dd.0));
    }

    pub fn fdiv_d(&mut self, dd: DReg, dn: DReg, dm: DReg) {
        self.emit(0x1E60_1800 | (u32::from(dm.0) << 16) | (u32::from(dn.0) << 5) | u32::from(dd.0));
    }

    pub fn fneg_d(&mut self, dd: DReg, dn: DReg) {
        self.emit(0x1E61_4000 | (u32::from(dn.0) << 5) | u32::from(dd.0));
    }

    pub fn fcmp_d(&mut self, dn: DReg, dm: DReg) {
        self.emit(0x1E60_2000 | (u32::from(dm.0) << 16) | (u32::from(dn.0) << 5));
    }

    pub fn fcmp_d_zero(&mut self, dn: DReg) {
        self.emit(0x1E60_2008 | (u32::from(dn.0) << 5));
    }

    // ---- Loads & Stores ----

    pub fn ldr_x(&mut self, rt: XReg, rn: XReg, byte_off: u32) {
        debug_assert!(byte_off % 8 == 0 && (byte_off / 8) < 4096);
        let imm12 = byte_off / 8;
        self.emit(0xF940_0000 | (imm12 << 10) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    pub fn str_x(&mut self, rt: XReg, rn: XReg, byte_off: u32) {
        debug_assert!(byte_off % 8 == 0 && (byte_off / 8) < 4096);
        let imm12 = byte_off / 8;
        self.emit(0xF900_0000 | (imm12 << 10) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    pub fn ldr_w(&mut self, rt: WReg, rn: XReg, byte_off: u32) {
        debug_assert!(byte_off % 4 == 0 && (byte_off / 4) < 4096);
        let imm12 = byte_off / 4;
        self.emit(0xB940_0000 | (imm12 << 10) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    pub fn str_w(&mut self, rt: WReg, rn: XReg, byte_off: u32) {
        debug_assert!(byte_off % 4 == 0 && (byte_off / 4) < 4096);
        let imm12 = byte_off / 4;
        self.emit(0xB900_0000 | (imm12 << 10) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    pub fn ldrb(&mut self, rt: WReg, rn: XReg, byte_off: u32) {
        debug_assert!(byte_off < 4096);
        self.emit(0x3940_0000 | (byte_off << 10) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    /// `LDRH Wt, [Xn, #byte_off]` (unsigned 16-bit load, `byte_off` must be even and `< 8192`).
    pub fn ldrh(&mut self, rt: WReg, rn: XReg, byte_off: u32) {
        debug_assert!(byte_off % 2 == 0 && (byte_off / 2) < 4096);
        let imm12 = byte_off / 2;
        self.emit(0x7940_0000 | (imm12 << 10) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    /// `LDR Xt, [Xn, Xm, LSL #3]`
    pub fn ldr_x_reg_lsl3(&mut self, rt: XReg, rn: XReg, rm: XReg) {
        self.emit(0xF860_7800 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    /// `STR Xt, [Xn, Xm, LSL #3]`
    pub fn str_x_reg_lsl3(&mut self, rt: XReg, rn: XReg, rm: XReg) {
        self.emit(0xF820_7800 | (u32::from(rm.0) << 16) | (u32::from(rn.0) << 5) | u32::from(rt.0));
    }

    /// `STP Xt1, Xt2, [SP, #imm]!` (pre-index, `imm` is multiple of 8 in `-512..=504`).
    pub fn stp_pre(&mut self, rt1: XReg, rt2: XReg, imm: i32) {
        debug_assert!(imm % 8 == 0 && (-512..=504).contains(&imm));
        let imm7 = ((imm / 8) as u32) & 0x7F;
        self.emit(0xA980_0000 | (imm7 << 15) | (u32::from(rt2.0) << 10) | (u32::from(SP.0) << 5) | u32::from(rt1.0));
    }

    /// `STP Xt1, Xt2, [SP, #imm]` (signed offset, `imm` is multiple of 8 in `-512..=504`).
    pub fn stp_off(&mut self, rt1: XReg, rt2: XReg, imm: i32) {
        debug_assert!(imm % 8 == 0 && (-512..=504).contains(&imm));
        let imm7 = ((imm / 8) as u32) & 0x7F;
        self.emit(0xA900_0000 | (imm7 << 15) | (u32::from(rt2.0) << 10) | (u32::from(SP.0) << 5) | u32::from(rt1.0));
    }

    /// `LDP Xt1, Xt2, [SP, #imm]` (signed offset).
    pub fn ldp_off(&mut self, rt1: XReg, rt2: XReg, imm: i32) {
        debug_assert!(imm % 8 == 0 && (-512..=504).contains(&imm));
        let imm7 = ((imm / 8) as u32) & 0x7F;
        self.emit(0xA940_0000 | (imm7 << 15) | (u32::from(rt2.0) << 10) | (u32::from(SP.0) << 5) | u32::from(rt1.0));
    }

    /// `LDP Xt1, Xt2, [SP], #imm` (post-index).
    pub fn ldp_post(&mut self, rt1: XReg, rt2: XReg, imm: i32) {
        debug_assert!(imm % 8 == 0 && (-512..=504).contains(&imm));
        let imm7 = ((imm / 8) as u32) & 0x7F;
        self.emit(0xA8C0_0000 | (imm7 << 15) | (u32::from(rt2.0) << 10) | (u32::from(SP.0) << 5) | u32::from(rt1.0));
    }
}

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod tests {
    use super::*;
    use crate::mem::JitArena;

    #[test]
    fn arm64_add_mul_fp_and_branches_execute_on_cpu() {
        let mut a = Asm::new();
        // extern "C" fn(i64, i64) -> i64: returns (x0 + x1) * 3 if x0 < x1 else (x0 - x1)
        let l_else = a.label();
        let l_done = a.label();
        a.cmp_w(W0, W1);
        a.b_cond(Cond::Ge, l_else);
        a.adds_w(W2, W0, W1);
        a.mov_imm32(W3, 3);
        a.smull(X0, W2, W3);
        a.b(l_done);
        a.bind(l_else);
        a.subs_w(W0, W0, W1);
        a.bind(l_done);
        a.ret();

        let words = a.finish().expect("assembles");
        let mut arena = JitArena::new();
        let entry = arena.emit(&words).expect("maps W^X");
        // SAFETY: `entry` is a valid AArch64 function following AAPCS64 taking (i64, i64) -> i64.
        let f: extern "C" fn(i64, i64) -> i64 = unsafe { std::mem::transmute(entry.start()) };
        assert_eq!(f(4, 10), 42);
        assert_eq!(f(10, 4), 6);
    }

    #[test]
    fn arm64_f64_and_bit_ops_execute_on_cpu() {
        let mut a = Asm::new();
        // extern "C" fn(u64, u64) -> u64: adds two f64s passed as raw bits
        a.fmov_d_from_x(D0, X0);
        a.fmov_d_from_x(D1, X1);
        a.fadd_d(D2, D0, D1);
        a.fmov_x_from_d(X0, D2);
        a.ret();

        let words = a.finish().expect("assembles");
        let mut arena = JitArena::new();
        let entry = arena.emit(&words).expect("maps W^X");
        // SAFETY: valid AAPCS64 function taking (u64, u64) -> u64.
        let f: extern "C" fn(u64, u64) -> u64 = unsafe { std::mem::transmute(entry.start()) };
        let res = f64::from_bits(f(1.5f64.to_bits(), 2.25f64.to_bits()));
        assert_eq!(res, 3.75);
    }

    #[test]
    fn arm64_fcvtzs_and_ucvtf_execute_on_cpu() {
        let mut a = Asm::new();
        // extern "C" fn(u64) -> u64: f64 -> fcvtzs -> u32 -> ucvtf -> f64 bits
        a.fmov_d_from_x(D0, X0);
        a.fcvtzs_x_from_d(X1, D0);
        a.ucvtf_d_from_w(D1, W1);
        a.fmov_x_from_d(X0, D1);
        a.ret();

        let words = a.finish().expect("assembles");
        let mut arena = JitArena::new();
        let entry = arena.emit(&words).expect("maps W^X");
        // SAFETY: valid AAPCS64 function taking u64 -> u64.
        let f: extern "C" fn(u64) -> u64 = unsafe { std::mem::transmute(entry.start()) };
        let res = f64::from_bits(f(3_000_000_000.75f64.to_bits()));
        assert_eq!(res, 3_000_000_000.0);
    }
}
