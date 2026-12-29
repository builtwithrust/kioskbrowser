//! One kiosk at a time, and the newest start wins: the one that is running is asked to close, or ended if it hangs.

use std::thread;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    OpenFileMappingW, PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, INFINITE, OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    ReleaseMutex, ResetEvent, SetEvent, TerminateProcess, WaitForSingleObject,
};
use windows::core::{HSTRING, Result};

/// Enough to write what is left of the log.
const PATIENCE: Duration = Duration::from_secs(8);
const ASK_EVERY: u32 = 250;

/// Held while the program runs. Belongs to the thread that took it.
pub struct Only {
    turn: HANDLE,
    leave: HANDLE,
    /// Shared with the next one, which must know whom to end.
    process: HANDLE,
}

impl Only {
    /// Waits until no other one runs. `name`: normally the same for every copy on this computer.
    pub fn take(name: &str) -> Result<Self> {
        let named = |what: &str| HSTRING::from(format!("Local\\builtwithrust.{name}.{what}"));
        let only = unsafe {
            Self {
                turn: CreateMutexW(None, false, &named("turn"))?,
                leave: CreateEventW(None, false, false, &named("leave"))?,
                process: CreateFileMappingW(
                    INVALID_HANDLE_VALUE,
                    None,
                    PAGE_READWRITE,
                    0,
                    size_of::<u32>() as u32,
                    &named("process"),
                )?,
            }
        };
        let mut since = Instant::now();
        while !only.my_turn() {
            // Again each time: somebody else may have taken the turn meanwhile.
            unsafe { SetEvent(only.leave)? };
            if since.elapsed() > PATIENCE {
                only.end_the_other();
                since = Instant::now();
            }
        }
        // What was meant for the other one.
        unsafe { ResetEvent(only.leave)? };
        only.with_process(|id| *id = std::process::id());
        Ok(only)
    }

    /// Ends the one that runs, and comes back when it is gone altogether: its exe can be replaced then.
    pub fn close_running(name: &str) -> Result<()> {
        let map = HSTRING::from(format!("Local\\builtwithrust.{name}.process"));
        let other = unsafe { OpenFileMappingW(FILE_MAP_WRITE.0, false, &map) };
        let Ok(process) = other else {
            return Ok(());
        };
        let mut id = 0;
        with(process, |other| id = *other);
        let running = unsafe {
            let _ = CloseHandle(process);
            OpenProcess(PROCESS_SYNCHRONIZE, false, id)
        };
        let only = Self::take(name)?;
        if let Ok(running) = running {
            // It gave up its place a moment before its end.
            unsafe {
                WaitForSingleObject(running, PATIENCE.as_millis() as u32);
                let _ = CloseHandle(running);
            }
        }
        drop(only);
        Ok(())
    }

    /// Calls `leave` when a newer one wants the place.
    pub fn when_replaced(&self, leave: impl FnOnce() + Send + 'static) {
        let event = self.leave.0 as usize;
        thread::spawn(move || {
            // Closed only when the program ends.
            if unsafe { WaitForSingleObject(HANDLE(event as *mut _), INFINITE) } == WAIT_OBJECT_0 {
                leave();
            }
        });
    }

    fn my_turn(&self) -> bool {
        // Abandoned: the other one crashed or was ended.
        matches!(
            unsafe { WaitForSingleObject(self.turn, ASK_EVERY) },
            WAIT_OBJECT_0 | WAIT_ABANDONED
        )
    }

    fn end_the_other(&self) {
        let mut other = 0;
        self.with_process(|id| other = *id);
        if other == 0 || other == std::process::id() {
            return;
        }
        unsafe {
            if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, other) {
                let _ = TerminateProcess(process, 1);
                let _ = CloseHandle(process);
            }
        }
    }

    fn with_process(&self, what: impl FnOnce(&mut u32)) {
        with(self.process, what);
    }
}

fn with(process: HANDLE, what: impl FnOnce(&mut u32)) {
    unsafe {
        let place: MEMORY_MAPPED_VIEW_ADDRESS = MapViewOfFile(process, FILE_MAP_WRITE, 0, 0, 0);
        if let Some(id) = place.Value.cast::<u32>().as_mut() {
            what(id);
            let _ = UnmapViewOfFile(place);
        }
    }
}

impl Drop for Only {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.turn);
            let _ = CloseHandle(self.turn);
            let _ = CloseHandle(self.process);
            // `leave` stays open: the thread waiting for it may outlive this by a moment.
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    #[test]
    fn an_installer_waits_until_it_is_closed() {
        let name = format!("kioskbrowser-test-close-{}", std::process::id());
        Only::close_running(&name).unwrap();
        let (gone, is_gone) = channel();
        let (ready, is_ready) = channel();
        let of_first = name.clone();
        let first = thread::spawn(move || {
            let only = Only::take(&of_first).unwrap();
            // Of this test's own process, which does not end: not waited for.
            only.with_process(|id| *id = 0);
            let (leave, asked) = channel();
            only.when_replaced(move || leave.send(()).unwrap());
            ready.send(()).unwrap();
            asked.recv_timeout(Duration::from_secs(5)).unwrap();
            gone.send(()).unwrap();
        });
        is_ready.recv().unwrap();
        Only::close_running(&name).unwrap();
        assert!(is_gone.try_recv().is_ok());
        first.join().unwrap();
    }

    #[test]
    fn the_newest_wins_and_the_first_is_asked() {
        let name = format!("kioskbrowser-test-{}", std::process::id());
        let (order, seen) = channel();
        let (ready, is_ready) = channel();
        let (first_name, first_order) = (name.clone(), order.clone());
        let first = thread::spawn(move || {
            let only = Only::take(&first_name).unwrap();
            let (leave, asked) = channel();
            only.when_replaced(move || leave.send(()).unwrap());
            ready.send(()).unwrap();
            asked.recv_timeout(Duration::from_secs(5)).unwrap();
            first_order.send("first asked").unwrap();
            drop(only);
        });
        is_ready.recv().unwrap();
        let only = Only::take(&name).unwrap();
        order.send("second runs").unwrap();
        first.join().unwrap();
        assert_eq!(
            [seen.recv().unwrap(), seen.recv().unwrap()],
            ["first asked", "second runs"]
        );
        // Not asked to leave by what was meant for the first.
        let (leave, asked) = channel();
        only.when_replaced(move || {
            let _ = leave.send(());
        });
        assert!(asked.recv_timeout(Duration::from_millis(400)).is_err());
    }
}
