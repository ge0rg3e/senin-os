//! GIO bindings shared by session bus workers. Each worker drives its own GLib context.
pub mod mpris;
use libloading::Library;
use std::{
    ffi::{c_char, c_void, CStr, CString},
    ptr::{null, null_mut},
};
pub type Ptr = *mut c_void;
pub type Str = *const c_char;
type Signal = unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr);
#[repr(C)]
pub struct Methods {
    pub call: unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr, Ptr),
    pub get: unsafe extern "C" fn(Ptr, Str, Str, Str, Str, Ptr, Ptr) -> Ptr,
    pub unused: [usize; 9],
}

macro_rules! bindings {
    ($($name:ident: $ty:ty),+ $(,)?) => {
        pub struct Gio { $(pub $name: $ty,)+ _library: Library }
        impl Gio {
            pub unsafe fn load() -> Result<Self, libloading::Error> {
                let lib = Library::new("libgio-2.0.so.0")?;
                Ok(Self { $($name: *lib.get(stringify!($name).as_bytes())?,)+ _library: lib })
            }
        }
    };
}

bindings! {
    g_filename_from_uri: unsafe extern "C" fn(Str,*mut Str,Ptr)->Ptr,
    g_free: unsafe extern "C" fn(Ptr),
    g_object_unref: unsafe extern "C" fn(Ptr),
    g_main_context_pop_thread_default: unsafe extern "C" fn(Ptr),
    g_main_context_unref: unsafe extern "C" fn(Ptr),
    g_main_context_new: unsafe extern "C" fn() -> Ptr,
    g_main_context_push_thread_default: unsafe extern "C" fn(Ptr),
    g_main_context_iteration: unsafe extern "C" fn(Ptr,i32) -> i32,
    g_bus_get_sync: unsafe extern "C" fn(i32,Ptr,Ptr) -> Ptr,
    g_dbus_connection_is_closed: unsafe extern "C" fn(Ptr)->i32,
    g_dbus_connection_set_exit_on_close: unsafe extern "C" fn(Ptr,i32),
    g_bus_unown_name: unsafe extern "C" fn(u32),
    g_dbus_node_info_unref: unsafe extern "C" fn(Ptr),
    g_bus_own_name_on_connection: unsafe extern "C" fn(Ptr,Str,u32,Ptr,Ptr,Ptr,Ptr) -> u32,
    g_dbus_node_info_new_for_xml: unsafe extern "C" fn(Str,Ptr)->Ptr,
    g_dbus_node_info_lookup_interface: unsafe extern "C" fn(Ptr,Str)->Ptr,
    g_dbus_connection_register_object: unsafe extern "C" fn(Ptr,Str,Ptr,*const Methods,Ptr,Ptr,Ptr)->u32,
    g_dbus_connection_signal_unsubscribe: unsafe extern "C" fn(Ptr,u32),
    g_dbus_connection_call_with_unix_fd_list_sync: unsafe extern "C" fn(Ptr,Str,Str,Str,Str,Ptr,Str,u32,i32,Ptr,*mut Ptr,Ptr,Ptr)->Ptr,
    g_dbus_connection_signal_subscribe: unsafe extern "C" fn(Ptr,Str,Str,Str,Str,Str,u32,Signal,Ptr,Ptr)->u32,
    g_dbus_connection_call_sync: unsafe extern "C" fn(Ptr,Str,Str,Str,Str,Ptr,Str,u32,i32,Ptr,Ptr)->Ptr,
    g_dbus_connection_emit_signal: unsafe extern "C" fn(Ptr,Str,Str,Str,Str,Ptr,Ptr)->i32,
    g_dbus_method_invocation_return_value: unsafe extern "C" fn(Ptr,Ptr),
    g_dbus_method_invocation_return_dbus_error: unsafe extern "C" fn(Ptr,Str,Str),
    g_dbus_is_name: unsafe extern "C" fn(Str)->i32,
    g_variant_is_object_path: unsafe extern "C" fn(Str)->i32,
    g_variant_get_child: unsafe extern "C" fn(Ptr,usize,Str,...),
    g_variant_get: unsafe extern "C" fn(Ptr,Str,...),
    g_variant_new: unsafe extern "C" fn(Str,...)->Ptr,
    g_variant_new_array: unsafe extern "C" fn(Str,*const Ptr,usize)->Ptr,
    g_variant_new_strv: unsafe extern "C" fn(*const Str,isize)->Ptr,
    g_variant_get_child_value: unsafe extern "C" fn(Ptr,usize)->Ptr,
    g_variant_is_of_type: unsafe extern "C" fn(Ptr,Str)->i32,
    g_variant_get_int32: unsafe extern "C" fn(Ptr)->i32,
    g_variant_get_boolean: unsafe extern "C" fn(Ptr)->i32,
    g_variant_lookup_value: unsafe extern "C" fn(Ptr,Str,Str)->Ptr,
    g_variant_get_fixed_array: unsafe extern "C" fn(Ptr,*mut usize,usize)->*const u8,
    g_variant_n_children: unsafe extern "C" fn(Ptr)->usize,
    g_dbus_connection_unregister_object: unsafe extern "C" fn(Ptr,u32)->i32,
    g_variant_dict_new: unsafe extern "C" fn(Ptr)->Ptr,
    g_variant_dict_insert_value: unsafe extern "C" fn(Ptr,Str,Ptr),
    g_variant_dict_unref: unsafe extern "C" fn(Ptr),
    g_variant_dict_end: unsafe extern "C" fn(Ptr)->Ptr,
    g_variant_unref: unsafe extern "C" fn(Ptr),
}

// Keep owned GVariant references scoped to the worker. Borrowed strings
// returned by "&s" must be copied before their containing variant is dropped.
pub struct Value<'a>(pub &'a Gio, pub Ptr);
impl Drop for Value<'_> {
    fn drop(&mut self) {
        unsafe { (self.0.g_variant_unref)(self.1) }
    }
}

impl Value<'_> {
    pub unsafe fn child(&self, index: usize) -> Value<'_> {
        Value(self.0, (self.0.g_variant_get_child_value)(self.1, index))
    }

    pub unsafe fn lookup(&self, key: &CStr, kind: &CStr) -> Option<Value<'_>> {
        let value = (self.0.g_variant_lookup_value)(self.1, key.as_ptr(), kind.as_ptr());
        if value.is_null() {
            None
        } else {
            Some(Value(self.0, value))
        }
    }

    pub unsafe fn flag(&self, key: &CStr, default: bool) -> bool {
        self.lookup(key, c"b")
            .map_or(default, |v| (self.0.g_variant_get_boolean)(v.1) != 0)
    }

    pub unsafe fn text(&self, key: &CStr) -> String {
        self.limited_text(key, 96)
    }
    pub unsafe fn limited_text(&self, key: &CStr, limit: usize) -> String {
        let Some(value) = self.lookup(key, c"s") else {
            return String::new();
        };
        let mut ptr: Str = null();
        (self.0.g_variant_get)(value.1, c"&s".as_ptr(), &mut ptr);
        CStr::from_ptr(ptr)
            .to_string_lossy()
            .chars()
            .filter(|ch| !ch.is_control())
            .take(limit)
            .collect()
    }
}
impl Gio {
    pub unsafe fn request(
        &self,
        conn: Ptr,
        (service, path): (&CStr, &CStr),
        interface: &CStr,
        method: &CStr,
        params: Ptr,
        reply: &CStr,
    ) -> Option<Value<'_>> {
        let value = (self.g_dbus_connection_call_sync)(
            conn,
            service.as_ptr(),
            path.as_ptr(),
            interface.as_ptr(),
            method.as_ptr(),
            params,
            reply.as_ptr(),
            1,
            750,
            null_mut(),
            null_mut(),
        );
        if value.is_null() {
            None
        } else {
            Some(Value(self, value))
        }
    }

    pub unsafe fn string(&self, params: Ptr, index: usize) -> CString {
        let mut value: Str = null();
        (self.g_variant_get_child)(params, index, c"&s".as_ptr(), &mut value);
        CStr::from_ptr(value).to_owned()
    }
}
