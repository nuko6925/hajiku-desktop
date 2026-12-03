//! 表示属性 (未確定文字列の下線)。入力中 = 点線、変換中の候補 = 太線

use std::cell::Cell;

use windows::core::{implement, Result, BSTR, GUID};
use windows_core::BOOL;
use windows::Win32::Foundation::{E_INVALIDARG, S_FALSE};
use windows::Win32::UI::TextServices::*;

use crate::{GUID_ATTR_CONVERTED, GUID_ATTR_INPUT};

#[implement(ITfDisplayAttributeInfo)]
pub struct AttrInfo {
    converted: bool,
}

pub fn attribute(converted: bool) -> TF_DISPLAYATTRIBUTE {
    TF_DISPLAYATTRIBUTE {
        crText: TF_DA_COLOR { r#type: TF_CT_NONE, ..Default::default() },
        crBk: TF_DA_COLOR { r#type: TF_CT_NONE, ..Default::default() },
        lsStyle: if converted { TF_LS_SOLID } else { TF_LS_DOT },
        fBoldLine: BOOL(converted as i32),
        crLine: TF_DA_COLOR { r#type: TF_CT_NONE, ..Default::default() },
        bAttr: if converted { TF_ATTR_TARGET_CONVERTED } else { TF_ATTR_INPUT },
    }
}

impl ITfDisplayAttributeInfo_Impl for AttrInfo_Impl {
    fn GetGUID(&self) -> Result<GUID> {
        Ok(if self.converted { GUID_ATTR_CONVERTED } else { GUID_ATTR_INPUT })
    }
    fn GetDescription(&self) -> Result<BSTR> {
        Ok(BSTR::from(if self.converted { "Hajiku 変換中" } else { "Hajiku 入力中" }))
    }
    fn GetAttributeInfo(&self, pda: *mut TF_DISPLAYATTRIBUTE) -> Result<()> {
        if pda.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe { *pda = attribute(self.converted) };
        Ok(())
    }
    fn SetAttributeInfo(&self, _: *const TF_DISPLAYATTRIBUTE) -> Result<()> {
        Ok(())
    }
    fn Reset(&self) -> Result<()> {
        Ok(())
    }
}

pub fn info(guid: &GUID) -> Option<ITfDisplayAttributeInfo> {
    if *guid == GUID_ATTR_INPUT {
        Some(AttrInfo { converted: false }.into())
    } else if *guid == GUID_ATTR_CONVERTED {
        Some(AttrInfo { converted: true }.into())
    } else {
        None
    }
}

#[implement(IEnumTfDisplayAttributeInfo)]
pub struct AttrEnum {
    pos: Cell<u32>,
}

impl AttrEnum {
    pub fn new() -> AttrEnum {
        AttrEnum { pos: Cell::new(0) }
    }
}

impl IEnumTfDisplayAttributeInfo_Impl for AttrEnum_Impl {
    fn Clone(&self) -> Result<IEnumTfDisplayAttributeInfo> {
        Ok(AttrEnum { pos: Cell::new(self.pos.get()) }.into())
    }
    fn Next(&self, count: u32, out: *mut Option<ITfDisplayAttributeInfo>, fetched: *mut u32) -> Result<()> {
        let mut n = 0;
        while n < count && self.pos.get() < 2 {
            let g = if self.pos.get() == 0 { GUID_ATTR_INPUT } else { GUID_ATTR_CONVERTED };
            unsafe { *out.add(n as usize) = info(&g) };
            self.pos.set(self.pos.get() + 1);
            n += 1;
        }
        if !fetched.is_null() {
            unsafe { *fetched = n };
        }
        if n == count {
            Ok(())
        } else {
            Err(S_FALSE.into())
        }
    }
    fn Reset(&self) -> Result<()> {
        self.pos.set(0);
        Ok(())
    }
    fn Skip(&self, count: u32) -> Result<()> {
        self.pos.set((self.pos.get() + count).min(2));
        Ok(())
    }
}
