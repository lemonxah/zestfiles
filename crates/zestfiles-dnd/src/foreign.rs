#![allow(unsafe_code)]

use std::ffi::c_void;
use std::ptr::NonNull;

use wayland_backend::client::{Backend, ObjectId};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy};

use crate::Error;

pub unsafe fn connection(display: NonNull<c_void>) -> Connection {
    Connection::from_backend(unsafe { Backend::from_foreign_display(display.as_ptr().cast()) })
}

pub unsafe fn surface(
    connection: &Connection,
    surface: NonNull<c_void>,
) -> Result<WlSurface, Error> {
    let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.as_ptr().cast()) }
        .map_err(|_| Error::InvalidSurface)?;
    WlSurface::from_id(connection, id).map_err(|_| Error::InvalidSurface)
}
