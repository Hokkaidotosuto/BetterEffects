//! Whether the computer runs on its battery.

/// The computer runs on a battery (a UPS counts as one on macOS): work nobody waits for is
/// left undone then. `false` where the system does not tell.
pub fn on_battery() -> bool {
    #[cfg(target_os = "macos")]
    {
        #[link(name = "IOKit", kind = "framework")]
        unsafe extern "C" {
            fn IOPSGetTimeRemainingEstimate() -> f64;
        }
        /// `kIOPSTimeRemainingUnlimited`; on a battery there is a time, or -1: not known yet.
        const UNLIMITED: f64 = -2.0;
        // SAFETY: takes nothing and returns a number.
        (unsafe { IOPSGetTimeRemainingEstimate() }) != UNLIMITED
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        /// `ACLineStatus` without the mains; 1: with it, 255: not known.
        const OFFLINE: u8 = 0;
        // SAFETY: plain numbers, for which zero is a value.
        let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
        // SAFETY: `status` is writable for the call.
        let known = unsafe { GetSystemPowerStatus(&mut status) } != 0;
        known && status.ACLineStatus == OFFLINE
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    /// As `pmset` has it.
    #[test]
    #[cfg(target_os = "macos")]
    fn it_is_what_the_systems_own_tool_says() {
        let out = std::process::Command::new("/usr/bin/pmset")
            .args(["-g", "batt"])
            .output()
            .unwrap();
        let mains = String::from_utf8_lossy(&out.stdout).contains("'AC Power'");
        assert_eq!(super::on_battery(), !mains);
    }

    #[test]
    #[cfg(windows)]
    fn a_computer_without_a_battery_is_not_on_it() {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        // SAFETY: as in `on_battery`.
        let status = unsafe {
            let mut status: SYSTEM_POWER_STATUS = std::mem::zeroed();
            assert_ne!(GetSystemPowerStatus(&mut status), 0);
            status
        };
        // (128: there is none.)
        if status.BatteryFlag == 128 {
            assert!(!super::on_battery());
        }
    }
}
