use sidestage_core::Res;
use serde_json::{Value, json};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::*;
use windows::Win32::System::Ole::{SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound};
use windows::Win32::UI::Accessibility::*;

pub struct Ui(IUIAutomation);

impl Ui {
    pub fn new() -> Res<Self> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let ui: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(|error| error.to_string())?;
            ui.SetAutoSetFocus(false).map_err(|error| error.to_string())?;
            Ok(Self(ui.into()))
        }
    }

    fn all(&self, window: HWND) -> windows::core::Result<Vec<IUIAutomationElement>> {
        unsafe {
            let found = self.0.ElementFromHandle(window)?.FindAll(TreeScope_Subtree, &self.0.ControlViewCondition()?)?;
            (0..found.Length()?.min(2000)).map(|index| found.GetElement(index)).collect()
        }
    }

    fn known(&self, window: HWND) -> windows::core::Result<Vec<IUIAutomationElement>> {
        unsafe {
            let cache = self.0.CreateCacheRequest()?;
            for property in [UIA_NamePropertyId, UIA_LocalizedControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_RuntimeIdPropertyId, UIA_IsEnabledPropertyId, UIA_HasKeyboardFocusPropertyId, UIA_IsOffscreenPropertyId, UIA_ValueValuePropertyId, UIA_ToggleToggleStatePropertyId, UIA_SelectionItemIsSelectedPropertyId, UIA_IsValuePatternAvailablePropertyId, UIA_IsTogglePatternAvailablePropertyId, UIA_IsSelectionItemPatternAvailablePropertyId, UIA_IsPasswordPropertyId] {
                cache.AddProperty(property)?;
            }
            cache.AddPattern(UIA_ValuePatternId)?;
            let found = self.0.ElementFromHandle(window)?.FindAllBuildCache(TreeScope_Subtree, &self.0.ControlViewCondition()?, &cache)?;
            (0..found.Length()?.min(4000)).map(|index| found.GetElement(index)).collect()
        }
    }

    pub fn elements(&self, window: HWND, wanted: &str, every: bool) -> Res<Vec<Value>> {
        let all = self.known(window).map_err(|error| error.to_string())?;
        let wanted = wanted.to_lowercase();
        Ok(all.iter().filter_map(|element| unsafe {
            let r = element.CachedBoundingRectangle().ok()?;
            let name = element.CachedName().ok()?.to_string();
            let yes = |property| element.GetCachedPropertyValue(property).ok().and_then(|value| bool::try_from(&value).ok()).unwrap_or(false);
            let has_value = yes(UIA_IsValuePatternAvailablePropertyId);
            let value = if has_value && !yes(UIA_IsPasswordPropertyId) { element.GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).and_then(|pattern| pattern.CachedValue()).ok().map(|value| value.to_string()) } else { None };
            let matches = wanted.is_empty() || name.to_lowercase().contains(&wanted) || value.as_ref().is_some_and(|value| value.to_lowercase().contains(&wanted));
            if r.right <= r.left || !matches || !(every || has_value || !name.is_empty()) {
                return None;
            }
            let mut one = json!({"id": id(element)?, "name": name, "kind": element.CachedLocalizedControlType().ok()?.to_string(), "x": (r.left + r.right) / 2, "y": (r.top + r.bottom) / 2});
            if let Some(value) = value {
                one["value"] = json!(value.chars().take(300).collect::<String>());
            }
            if yes(UIA_IsTogglePatternAvailablePropertyId) {
                let state = element.GetCachedPropertyValue(UIA_ToggleToggleStatePropertyId).ok().and_then(|value| i32::try_from(&value).ok());
                one["checked"] = json!(state == Some(1));
            }
            if yes(UIA_IsSelectionItemPatternAvailablePropertyId) {
                one["selected"] = json!(yes(UIA_SelectionItemIsSelectedPropertyId));
            }
            for (key, flag) in [("focused", element.CachedHasKeyboardFocus()), ("offscreen", element.CachedIsOffscreen())] {
                if flag.is_ok_and(|flag| flag.as_bool()) {
                    one[key] = json!(true);
                }
            }
            if element.CachedIsEnabled().is_ok_and(|enabled| !enabled.as_bool()) {
                one["disabled"] = json!(true);
            }
            Some(one)
        }).collect())
    }

    fn one(&self, window: HWND, wanted: &str) -> Res<IUIAutomationElement> {
        let all = self.known(window).map_err(|error| error.to_string())?;
        if let Some(found) = all.iter().find(|element| id(element).is_some_and(|id| id == wanted)) {
            return Ok(found.clone());
        }
        let named: Vec<_> = all.iter().filter(|element| unsafe { element.CachedName() }.is_ok_and(|name| name == wanted)).collect();
        let able: Vec<_> = named.iter().filter(|element| usable(element)).collect();
        match able.as_slice() {
            [] if named.is_empty() => Err(format!("no control is named {wanted}")),
            [] => Err(format!("{wanted} cannot be pressed or changed; click its coordinates")),
            [found] => Ok((**found).clone()),
            many => Err(format!("{} controls are named {wanted}; use one of these ids: {}", many.len(), many.iter().filter_map(|element| id(element)).collect::<Vec<_>>().join(", "))),
        }
    }

    pub fn invoke(&self, window: HWND, wanted: &str) -> Res<&'static str> {
        let found = self.one(window, wanted)?;
        let error = |error: windows::core::Error| error.to_string();
        unsafe {
            if let Ok(pattern) = found.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return pattern.Invoke().map(|()| "pressed").map_err(error);
            }
            if let Ok(pattern) = found.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                return pattern.Toggle().map(|()| "toggled").map_err(error);
            }
            if let Ok(pattern) = found.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                return pattern.Select().map(|()| "selected").map_err(error);
            }
            if let Ok(pattern) = found.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                return pattern.Expand().map(|()| "opened").map_err(error);
            }
        }
        if unsafe { found.CurrentIsKeyboardFocusable() }.is_ok_and(|able| able.as_bool()) && unsafe { found.SetFocus() }.is_ok() {
            return Ok("focused");
        }
        Err(format!("{wanted} cannot be pressed; click its coordinates"))
    }

    pub fn focused(&self, window: HWND) -> Option<Value> {
        let all = self.elements(window, "", true).ok()?;
        let mut one = all.into_iter().rfind(|one| one["focused"] == true)?;
        if let Some(value) = one["value"].as_str() && value.chars().count() > 200 {
            let tail: Vec<char> = value.chars().rev().take(200).collect();
            one["value"] = json!(format!("…{}", tail.into_iter().rev().collect::<String>()));
        }
        Some(one)
    }

    pub fn press_at(&self, window: HWND, x: i32, y: i32) -> bool {
        self.all(window).unwrap_or_default().iter().any(|element| unsafe {
            let inside = element.CurrentBoundingRectangle().is_ok_and(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom);
            inside && element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok_and(|pattern| pattern.Invoke().is_ok())
        })
    }

    pub fn set_value(&self, window: HWND, wanted: &str, value: &str) -> Res<()> {
        let found = self.one(window, wanted)?;
        let pattern = unsafe { found.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }.map_err(|_| format!("{wanted} does not take a value; click it and type"))?;
        let now = || unsafe { pattern.CurrentValue() }.map(|value| value.to_string()).unwrap_or_default();
        let holds = || (0..15).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            now().replace("\r\n", "\n") == value.replace("\r\n", "\n")
        });
        let set = unsafe { pattern.SetValue(&windows::core::BSTR::from(value)) };
        if set.is_ok() && holds() {
            return Ok(());
        }
        unsafe {
            if let Ok(list) = found.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                let _ = list.Expand();
                std::thread::sleep(std::time::Duration::from_millis(250));
                let owner = crate::screen::pid(window);
                let choices = crate::screen::windows().into_iter().filter(|&one| crate::screen::pid(one) == owner).filter_map(|window| self.all(window).ok()).flatten();
                for choice in choices.filter(|choice| choice.CurrentName().is_ok_and(|name| name == value)) {
                    if let Ok(item) = choice.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) && item.Select().is_ok() {
                        let _ = list.Collapse();
                        if holds() {
                            return Ok(());
                        }
                    }
                }
                let _ = list.Collapse();
            }
        }
        Err(format!("{wanted} did not take the value; it still holds {:?}. Click it and type instead", now()))
    }

    fn document(&self, window: HWND, focus: HWND) -> Option<IUIAutomationTextPattern> {
        let read = |element: &IUIAutomationElement| unsafe { element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }.ok();
        let direct = unsafe { self.0.ElementFromHandle(focus) }.ok().and_then(|element| read(&element));
        direct.or_else(|| self.all(window).ok()?.iter().find_map(read))
    }

    pub fn text(&self, window: HWND, focus: HWND) -> Res<String> {
        let pattern = self.document(window, focus).ok_or("nothing here exposes text")?;
        unsafe { pattern.DocumentRange().and_then(|range| range.GetText(-1)) }.map(|text| text.to_string()).map_err(|error| error.to_string())
    }

    pub fn selection(&self, window: HWND, focus: HWND) -> Res<String> {
        let pattern = self.document(window, focus).ok_or("nothing here exposes text")?;
        unsafe { pattern.GetSelection().and_then(|ranges| ranges.GetElement(0)).and_then(|range| range.GetText(-1)) }.map(|text| text.to_string()).map_err(|error| error.to_string())
    }
}

fn id(element: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let array = element.GetRuntimeId().ok()?;
        let (low, high) = (SafeArrayGetLBound(array, 1).ok()?, SafeArrayGetUBound(array, 1).ok()?);
        let mut parts = Vec::new();
        for index in low..=high {
            let mut part = 0i32;
            SafeArrayGetElement(array, &index, &mut part as *mut i32 as *mut std::ffi::c_void).ok()?;
            parts.push(format!("{part:x}"));
        }
        let _ = SafeArrayDestroy(array);
        Some(parts.join("."))
    }
}

fn usable(element: &IUIAutomationElement) -> bool {
    [UIA_InvokePatternId, UIA_TogglePatternId, UIA_SelectionItemPatternId, UIA_ExpandCollapsePatternId, UIA_ValuePatternId].into_iter().any(|pattern| unsafe { element.GetCurrentPattern(pattern) }.is_ok())
}
