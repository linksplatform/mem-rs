use {
    std::{
        ffi::c_void,
        fs::File,
        io,
        ops::Range,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr,
    },
    windows_sys::Win32::{
        Foundation::ERROR_IO_PENDING,
        System::{
            IO::{DeviceIoControl, GetOverlappedResult, OVERLAPPED},
            Ioctl::{FILE_ZERO_DATA_INFORMATION, FSCTL_SET_SPARSE, FSCTL_SET_ZERO_DATA},
            Threading::CreateEventW,
        },
    },
};

pub(super) struct SparseControls(OwnedHandle);

impl SparseControls {
    pub(super) fn new(file: &File) -> io::Result<Self> {
        // A caller can supply a file opened for overlapped I/O. Give each
        // growth its own event so waiting does not depend on other file I/O.
        // SAFETY: null pointers request default security and an unnamed event.
        let event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `event` is a new handle owned by this function.
        let controls = Self(unsafe { OwnedHandle::from_raw_handle(event) });
        // FSCTL_SET_SPARSE interprets an absent input as setting the flag.
        controls.control(file, FSCTL_SET_SPARSE, ptr::null(), 0)?;
        Ok(controls)
    }

    pub(super) fn zero(&self, file: &File, range: Range<u64>) -> io::Result<()> {
        let data = FILE_ZERO_DATA_INFORMATION {
            FileOffset: i64::try_from(range.start).map_err(io::Error::other)?,
            BeyondFinalZero: i64::try_from(range.end).map_err(io::Error::other)?,
        };
        self.control(
            file,
            FSCTL_SET_ZERO_DATA,
            ptr::from_ref(&data).cast(),
            size_of::<FILE_ZERO_DATA_INFORMATION>() as u32,
        )
    }

    fn control(
        &self,
        file: &File,
        code: u32,
        input: *const c_void,
        input_size: u32,
    ) -> io::Result<()> {
        let handle = file.as_raw_handle();
        // The low bit suppresses notifications on any completion port the
        // caller attached to this file. Only our event receives completion.
        let event = self.0.as_raw_handle().map_addr(|addr| addr | 1);
        let mut operation = OVERLAPPED { hEvent: event, ..OVERLAPPED::default() };
        let mut transferred = 0;
        // SAFETY: callers provide the expected input buffer for the control
        // code. Both buffers, the file and the event stay live until any
        // pending operation completes below.
        if unsafe {
            DeviceIoControl(
                handle,
                code,
                input,
                input_size,
                ptr::null_mut(),
                0,
                &mut transferred,
                &mut operation,
            )
        } != 0
        {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error().and_then(|code| u32::try_from(code).ok()) != Some(ERROR_IO_PENDING)
        {
            return Err(error);
        }
        // SAFETY: this is the same handle and OVERLAPPED used for the request.
        if unsafe { GetOverlappedResult(handle, &operation, &mut transferred, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
