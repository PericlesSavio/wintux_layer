//! Draws with OpenGL as games made for the engine of Quake do, and reads the screen back.

#![no_std]
#![no_main]

mod windows;
use core::mem::transmute;
use core::ptr::null;
use windows::*;

#[link(name = "opengl32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn glArrayElement(index: u32);
    fn glBegin(shape: u32);
    fn glBindTexture(kind: u32, texture: u32);
    fn glBlendFunc(source: u32, target: u32);
    fn glClear(what: u32);
    fn glClearColor(red: u32, green: u32, blue: u32, opacity: u32);
    fn glColor3ub(red: u32, green: u32, blue: u32);
    fn glColor4ub(red: u32, green: u32, blue: u32, opacity: u32);
    fn glDepthFunc(compare: u32);
    fn glDisable(what: u32);
    fn glDrawElements(shape: u32, count: u32, kind: u32, indexes: *const u16);
    fn glEnable(what: u32);
    fn glEnableClientState(array: u32);
    fn glEnd();
    fn glGetError() -> u32;
    fn glGetString(name: u32) -> *const u8;
    fn glLoadIdentity();
    fn glMatrixMode(mode: u32);
    fn glOrtho(left: u64, right: u64, bottom: u64, top: u64, near: u64, far: u64);
    fn glPopMatrix();
    fn glPushMatrix();
    fn glReadPixels(x: u32, y: u32, width: u32, height: u32, format: u32, kind: u32, to: *mut [u8; 4]);
    fn glTexCoord2f(u: u32, v: u32);
    fn glTexEnvi(target: u32, name: u32, value: u32);
    fn glTexImage2D(
        target: u32,
        level: u32,
        inside: u32,
        width: u32,
        height: u32,
        border: u32,
        format: u32,
        kind: u32,
        points: *const [u8; 4],
    );
    fn glTexParameteri(target: u32, name: u32, value: u32);
    fn glTranslatef(x: u32, y: u32, z: u32);
    fn glVertex3f(x: u32, y: u32, z: u32);
    fn glVertexPointer(count: u32, kind: u32, step: u32, from: *const [u32; 3]);
    fn wglCreateContext(on: u32) -> u32;
    fn wglDeleteContext(context: u32) -> i32;
    fn wglGetCurrentContext() -> u32;
    fn wglGetProcAddress(name: *const i8) -> u32;
    fn wglMakeCurrent(on: u32, context: u32) -> i32;
}

#[link(name = "gdi32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn ChoosePixelFormat(on: u32, wanted: *const [u8; 40]) -> i32;
    fn SetPixelFormat(on: u32, format: i32, wanted: *const [u8; 40]) -> i32;
    fn SwapBuffers(on: u32) -> i32;
}

#[link(name = "user32", kind = "raw-dylib", import_name_type = "undecorated")]
unsafe extern "stdcall" {
    fn GetDC(window: u32) -> u32;
}

/// Numbers by their bits: there is no library for floating numbers here.
const HALF: u32 = 0x3F00_0000;
const ONE: u32 = 0x3F80_0000;
const TEN: u32 = 0x4120_0000;
const FORTY: u32 = 0x4220_0000;

const TRIANGLES: u32 = 4;
const QUADS: u32 = 7;
const TEXTURE: u32 = 0x0DE1;
const DEPTH_TEST: u32 = 0x0B71;
const BLEND: u32 = 0x0BE2;
const CORNERS: u32 = 0x8074;
const BYTES: u32 = 0x1401;
const RGBA: u32 = 0x1908;

/// The color of a point, counted from the bottom.
fn point(x: u32, y: u32) -> [u8; 3] {
    let mut color = [[0; 4]; 2];
    // SAFETY: the two points fit.
    unsafe { glReadPixels(x, y, 2, 1, RGBA, BYTES, color.as_mut_ptr()) };
    let [red, green, blue, _] = color[0];
    [red, green, blue]
}

/// A square from the corner of the screen, 40 points wide, at a depth.
fn square(depth: u32) {
    // SAFETY: the functions only take numbers.
    unsafe {
        glBegin(QUADS);
        for (x, y) in [(0, 0), (FORTY, 0), (FORTY, FORTY), (0, FORTY)] {
            glTexCoord2f(if x == 0 { 0 } else { ONE }, if y == 0 { 0 } else { ONE });
            glVertex3f(x, y, depth);
        }
        glEnd();
    }
}

#[unsafe(no_mangle)]
extern "C" fn start() -> ! {
    // SAFETY: every pointer is valid during the call that receives it, and the arrays while they are used.
    unsafe {
        let class = [0, DefWindowProcA as *const () as u32, 0, 0, 0, 0, 0, 0, 0, c"Game".as_ptr() as u32];
        RegisterClassA(&class);
        let window = CreateWindowExA(0, c"Game".as_ptr(), null(), 0x9000_0000, 0, 0, 640, 480, 0, 0, 0, 0);
        let on = GetDC(window);
        let mut wanted = [0_u8; 40];
        // Its size and version; drawn in a window, by OpenGL, with two pictures; colors of 32 bits; depth of 16.
        (wanted[0], wanted[2], wanted[4], wanted[9], wanted[23]) = (40, 1, 0x4 | 0x20 | 0x1, 32, 16);
        let format = ChoosePixelFormat(on, &wanted);
        check("format", format != 0 && SetPixelFormat(on, format, &wanted) != 0);
        glBegin(TRIANGLES);
        let context = wglCreateContext(on);
        check("context", context != 0 && wglGetCurrentContext() == 0);
        check("current", wglMakeCurrent(on, context) != 0 && wglGetCurrentContext() == context);
        check("name", !glGetString(0x1F02).is_null() && glGetError() == 0);

        glClearColor(0, 0, ONE, ONE);
        glClear(0x4000 | 0x100);
        check("clear", point(5, 5) == [0, 0, 255]);

        // One unit for each point, from the bottom: 640, 480 and depths from -1 to 1.
        glMatrixMode(0x1701);
        glLoadIdentity();
        glOrtho(0, 0x4084_0000 << 32, 0, 0x407E_0000 << 32, 0xBFF0_0000 << 32, 0x3FF0_0000 << 32);
        glMatrixMode(0x1700);
        glLoadIdentity();
        glColor3ub(255, 0, 0);
        square(0);
        check("square", point(5, 5) == [255, 0, 0] && point(38, 38) == [255, 0, 0]);
        check("outside", point(41, 5) == [0, 0, 255] && point(5, 41) == [0, 0, 255]);

        glPushMatrix();
        glTranslatef(FORTY, 0, 0);
        glColor3ub(0, 255, 0);
        square(0);
        glPopMatrix();
        check("moved", point(45, 5) == [0, 255, 0] && point(5, 5) == [255, 0, 0]);

        // The depth that is nearer stays, and another layer goes only over the same depth.
        glEnable(DEPTH_TEST);
        glDepthFunc(0x203);
        glColor3ub(255, 255, 255);
        square(HALF);
        glColor3ub(1, 2, 3);
        square(0);
        check("behind", point(5, 5) == [255, 255, 255]);

        let points: [[u8; 4]; 4] = [[200, 0, 0, 255], [0, 200, 0, 255], [0, 0, 200, 255], [100, 100, 100, 0]];
        glBindTexture(TEXTURE, 9);
        glTexParameteri(TEXTURE, 0x2800, 0x2600);
        glTexParameteri(TEXTURE, 0x2801, 0x2600);
        glTexImage2D(TEXTURE, 0, 4, 2, 2, 0, RGBA, BYTES, points.as_ptr());
        glTexEnvi(0x2300, 0x2200, 0x1E01);
        glEnable(TEXTURE);
        glEnable(BLEND);
        glDepthFunc(0x202);
        glBlendFunc(0, 0x300);
        square(HALF);
        check("light", point(5, 5) == [200, 0, 0] && point(30, 5) == [0, 200, 0] && point(5, 30) == [0, 0, 200]);
        glDisable(DEPTH_TEST);
        glDisable(TEXTURE);
        glBlendFunc(0x302, 0x303);
        glColor4ub(0, 255, 0, 0);
        square(HALF);
        check("seen through", point(5, 5) == [200, 0, 0]);
        glDisable(BLEND);

        // Corners from arrays, one at a time and all at once.
        let corners = [[0, 0, 0], [TEN, 0, 0], [0, TEN, 0]];
        glVertexPointer(3, 0x1406, 0, corners.as_ptr());
        glEnableClientState(CORNERS);
        glColor3ub(9, 8, 7);
        glBegin(TRIANGLES);
        (0..3).for_each(|at| glArrayElement(at));
        glEnd();
        check("from arrays", point(2, 2) == [9, 8, 7] && point(9, 9) != [9, 8, 7]);
        glColor3ub(7, 8, 9);
        glDrawElements(TRIANGLES, 3, 0x1403, [0_u16, 1, 2].as_ptr());
        check("by numbers", point(2, 2) == [7, 8, 9] && glGetError() == 0);

        glEnd();
        check("an end without a start", glGetError() == 0x502 && glGetError() == 0);
        check("no extension with this name", wglGetProcAddress(c"glNothingARB".as_ptr()) == 0);
        // Games take the addresses of everything, even of what they never call.
        let library = LoadLibraryA(c"opengl32.dll".as_ptr());
        check("what is missing has an address", GetProcAddress(library, c"glRenderMode".as_ptr()) != 0);
        let flush = GetProcAddress(library, c"glFlush".as_ptr());
        transmute::<u32, extern "stdcall" fn()>(flush)();
        check("shown", SwapBuffers(on) != 0);
        check("end", wglMakeCurrent(0, 0) != 0 && wglDeleteContext(context) != 0);
    }
    print(b"ok");
    finish(0)
}
