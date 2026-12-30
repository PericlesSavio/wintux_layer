//! Calculations with rectangles, which are left, top, right and bottom.

use crate::api::error::{Error, success};
use crate::api::{Export, export, gdi32};
use crate::guest::{Address, BadAddress};

pub fn exports() -> Vec<Export> {
    vec![
        export("FillRect", 12, fill_rect as extern "stdcall" fn(_, _, _) -> _),
        export("FrameRect", 12, frame_rect as extern "stdcall" fn(_, _, _) -> _),
        export("InvertRect", 8, invert_rect as extern "stdcall" fn(_, _) -> _),
        export("PtInRect", 12, is_in_rect as extern "stdcall" fn(_, _, _) -> _),
        export("SetRect", 20, set_rect as extern "stdcall" fn(_, _, _, _, _) -> _),
        export("OffsetRect", 12, offset_rect as extern "stdcall" fn(_, _, _) -> _),
        export("CopyRect", 8, copy_rect as extern "stdcall" fn(_, _) -> _),
        export("EqualRect", 8, equal_rect as extern "stdcall" fn(_, _) -> _),
        export("InflateRect", 12, inflate_rect as extern "stdcall" fn(_, _, _) -> _),
        export("IntersectRect", 12, intersect_rect as extern "stdcall" fn(_, _, _) -> _),
        export("IsRectEmpty", 4, is_rect_empty as extern "stdcall" fn(_) -> _),
        export("SetRectEmpty", 4, set_rect_empty as extern "stdcall" fn(_) -> _),
        export("SubtractRect", 12, subtract_rect as extern "stdcall" fn(_, _, _) -> _),
        export("UnionRect", 12, union_rect as extern "stdcall" fn(_, _, _) -> _),
    ]
}

type Rect = [i32; 4];

fn read(from: Address) -> Result<Rect, BadAddress> {
    from.read_numbers().map(|sides| sides.map(u32::cast_signed))
}

fn write(to: Address, rect: Rect) -> Result<(), Error> {
    Ok(to.write_numbers(&rect.map(i32::cast_unsigned))?)
}

const fn is_empty([left, top, right, bottom]: Rect) -> bool {
    left >= right || top >= bottom
}

extern "stdcall" fn is_rect_empty(rect: Address) -> i32 {
    read(rect).is_ok_and(is_empty).into()
}

extern "stdcall" fn equal_rect(first: Address, second: Address) -> i32 {
    read(first).and_then(|first| Ok(first == read(second)?)).unwrap_or(false).into()
}

extern "stdcall" fn set_rect_empty(rect: Address) -> i32 {
    success(write(rect, [0; 4]))
}

extern "stdcall" fn copy_rect(to: Address, from: Address) -> i32 {
    success(read(from).map_err(Error::from).and_then(|rect| write(to, rect)))
}

/// Moves each side out by these distances, or in when they are negative.
extern "stdcall" fn inflate_rect(place: Address, x: i32, y: i32) -> i32 {
    success(read(place).map_err(Error::from).and_then(|[left, top, right, bottom]| {
        let sides = [left.wrapping_sub(x), top.wrapping_sub(y), right.wrapping_add(x), bottom.wrapping_add(y)];
        write(place, sides)
    }))
}

/// Writes a rectangle made from two others, or an empty one. Returns whether it is not empty.
fn combine(to: Address, first: Address, second: Address, action: impl FnOnce(Rect, Rect) -> Rect) -> i32 {
    let both = || {
        let rect = action(read(first)?, read(second)?);
        let rect = if is_empty(rect) { [0; 4] } else { rect };
        write(to, rect)?;
        // Being empty is not a failure, so there is no reason to give.
        if is_empty(rect) { Err(Error(0)) } else { Ok(()) }
    };
    success(both())
}

extern "stdcall" fn intersect_rect(to: Address, first: Address, second: Address) -> i32 {
    combine(to, first, second, |a, b| [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])])
}

/// The smallest rectangle around both, of which an empty one does not count.
extern "stdcall" fn union_rect(to: Address, first: Address, second: Address) -> i32 {
    combine(to, first, second, |a, b| match (is_empty(a), is_empty(b)) {
        (true, _) => b,
        (_, true) => a,
        _ => [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])],
    })
}

/// The first one without the second. Only a part that goes from one side to the other can be taken out: what is left has
/// to be a rectangle.
extern "stdcall" fn subtract_rect(to: Address, first: Address, second: Address) -> i32 {
    combine(to, first, second, |[left, top, right, bottom], [from_x, from_y, to_x, to_y]| {
        let is_apart = from_x.max(left) >= to_x.min(right) || from_y.max(top) >= to_y.min(bottom);
        let (is_as_wide, is_as_high) = (from_x <= left && to_x >= right, from_y <= top && to_y >= bottom);
        match (is_as_wide, is_as_high) {
            _ if is_apart => [left, top, right, bottom],
            (true, true) => [0; 4],
            (true, false) if from_y <= top => [left, to_y, right, bottom],
            (true, false) if to_y >= bottom => [left, top, right, from_y],
            (false, true) if from_x <= left => [to_x, top, right, bottom],
            (false, true) if to_x >= right => [left, top, from_x, bottom],
            _ => [left, top, right, bottom],
        }
    })
}

/// The left and the top edges are inside; the other ones are not.
extern "stdcall" fn is_in_rect(rectangle: Address, x: i32, y: i32) -> i32 {
    rectangle
        .read_numbers()
        .is_ok_and(|edges| {
            let [left, top, right, bottom] = edges.map(u32::cast_signed);
            (left..right).contains(&x) && (top..bottom).contains(&y)
        })
        .into()
}

extern "stdcall" fn set_rect(to: Address, left: i32, top: i32, right: i32, bottom: i32) -> i32 {
    success(to.write_numbers(&[left, top, right, bottom].map(i32::cast_unsigned)).map_err(Error::from))
}

extern "stdcall" fn offset_rect(rect: Address, x: i32, y: i32) -> i32 {
    let moved = rect.read_numbers().map(|[left, top, right, bottom]| {
        let by = [x, y, x, y];
        [left, top, right, bottom]
            .map(u32::cast_signed)
            .iter()
            .zip(by)
            .map(|(side, by)| side.wrapping_add(by))
            .collect::<Vec<_>>()
    });
    success(
        moved
            .and_then(|sides| rect.write_numbers(&sides.into_iter().map(i32::cast_unsigned).collect::<Vec<_>>()))
            .map_err(Error::from),
    )
}

pub(super) extern "stdcall" fn fill_rect(context: u32, rect: Address, brush: u32) -> i32 {
    let fill = || {
        let rect = rect.read_numbers::<4>()?.map(u32::cast_signed);
        gdi32::fill_rect(context, rect, brush)
    };
    success(fill())
}

/// The edge of a rectangle, one dot wide.
extern "stdcall" fn frame_rect(context: u32, rect: Address, brush: u32) -> i32 {
    let frame = || {
        let [left, top, right, bottom] = rect.read_numbers::<4>()?.map(u32::cast_signed);
        for side in [
            [left, top, right, top + 1],
            [left, bottom - 1, right, bottom],
            [left, top, left + 1, bottom],
            [right - 1, top, right, bottom],
        ] {
            gdi32::fill_rect(context, side, brush)?;
        }
        Ok(())
    };
    success(frame())
}

pub(super) extern "stdcall" fn invert_rect(context: u32, rect: Address) -> i32 {
    let invert = || {
        let rect = rect.read_numbers::<4>()?.map(u32::cast_signed);
        gdi32::invert_rect(context, rect)
    };
    success(invert())
}
