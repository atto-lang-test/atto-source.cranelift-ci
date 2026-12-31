//! `TenantVmCApi.h`, version 1.
use std::ffi::{CStr, CString, c_char, c_void};

macro_rules! handle {
    ($name:ident) => {
        /// Handles may be used from any thread, as the header says.
        #[derive(Clone, Copy)]
        #[repr(transparent)]
        pub struct $name(*mut c_void);
        unsafe impl Send for $name {}
        unsafe impl Sync for $name {}
        impl $name {
            fn some(self) -> Option<Self> {
                (!self.0.is_null()).then_some(self)
            }
        }
    };
}
handle!(Host);
handle!(Vm);
handle!(Actor);
handle!(Guest);

#[link(name = "tenantvm")]
unsafe extern "C" {
    fn ores_vm_c_api_version() -> u32;
    fn ores_vm_c_host_new(carriers: u32, max_vms: u32) -> Host;
    fn ores_vm_c_host_free(host: Host);
    fn ores_vm_c_guest_load(path: *const c_char, sha256: *const c_char) -> Guest;
    fn ores_vm_c_guest_free(guest: Guest);
    fn ores_vm_c_open_guest(
        host: Host,
        tenant: *const c_char,
        guest: Guest,
        deadline_ms: u32,
        status: *mut i32,
    ) -> Vm;
    fn ores_vm_c_vm_free(vm: Vm);
    fn ores_vm_c_spawn(host: Host, vm: Vm, kind: u32, status: *mut i32) -> Actor;
    fn ores_vm_c_actor_free(actor: Actor);
    fn ores_vm_c_call(
        host: Host,
        actor: Actor,
        input: *const u8,
        input_length: u32,
        output: *mut u8,
        output_capacity: u32,
        output_length: *mut u32,
    ) -> i32;
    fn ores_vm_c_kill(host: Host, vm: Vm) -> i32;
    fn ores_vm_c_wait_closed(host: Host, vm: Vm) -> i32;
    fn ores_vm_c_status_name(status: i32) -> *const c_char;
    fn ores_vm_c_reason_name(reason: i32) -> *const c_char;
}

fn text(value: &str) -> CString {
    CString::new(value).expect("no NUL")
}
fn name(raw: *const c_char) -> &'static str {
    // SAFETY: both name functions return static strings for every input.
    unsafe { CStr::from_ptr(raw) }.to_str().expect("ASCII name")
}

pub fn api_version() -> u32 {
    unsafe { ores_vm_c_api_version() }
}
pub fn load(path: &str, sha256: &str) -> Option<Guest> {
    let (path, sha256) = (text(path), text(sha256));
    unsafe { ores_vm_c_guest_load(path.as_ptr(), sha256.as_ptr()) }.some()
}
impl Host {
    pub fn new(carriers: u32, max_vms: u32) -> Option<Host> {
        unsafe { ores_vm_c_host_new(carriers, max_vms) }.some()
    }
    pub fn open(self, tenant: &str, guest: Guest, deadline_ms: u32) -> Result<Vm, &'static str> {
        let (tenant, mut status) = (text(tenant), 0);
        unsafe { ores_vm_c_open_guest(self, tenant.as_ptr(), guest, deadline_ms, &mut status) }
            .some()
            .ok_or_else(|| name(unsafe { ores_vm_c_status_name(status) }))
    }
    pub fn spawn(self, vm: Vm, kind: u32) -> Result<Actor, &'static str> {
        let mut status = 0;
        unsafe { ores_vm_c_spawn(self, vm, kind, &mut status) }
            .some()
            .ok_or_else(|| name(unsafe { ores_vm_c_status_name(status) }))
    }
    /// The status name, and the reply if there is one.
    pub fn call(self, actor: Actor, input: &[u8], output: &mut [u8]) -> (&'static str, usize) {
        let mut length = 0;
        let status = unsafe {
            ores_vm_c_call(
                self,
                actor,
                input.as_ptr(),
                input.len() as u32,
                output.as_mut_ptr(),
                output.len() as u32,
                &mut length,
            )
        };
        (
            name(unsafe { ores_vm_c_status_name(status) }),
            length as usize,
        )
    }
    pub fn kill(self, vm: Vm) {
        unsafe { ores_vm_c_kill(self, vm) };
    }
    pub fn wait_closed(self, vm: Vm) -> &'static str {
        name(unsafe { ores_vm_c_reason_name(ores_vm_c_wait_closed(self, vm)) })
    }
    /// # Safety
    /// No other call may be using the handles, and none may be used afterwards.
    pub unsafe fn free(self, guest: Guest, vms: &[Vm], actors: &[Actor]) {
        unsafe {
            actors.iter().for_each(|a| ores_vm_c_actor_free(*a));
            vms.iter().for_each(|v| ores_vm_c_vm_free(*v));
            ores_vm_c_host_free(self);
            ores_vm_c_guest_free(guest);
        }
    }
    /// # Safety
    /// As for `free`, for this VM and actor only.
    pub unsafe fn free_tenant(self, vm: Vm, actor: Actor) {
        unsafe {
            ores_vm_c_actor_free(actor);
            ores_vm_c_vm_free(vm);
        }
    }
}
