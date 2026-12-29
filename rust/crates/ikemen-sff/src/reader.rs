//! Cursor over an in-memory SFF file with Go-style short-read errors.

use crate::SffError;

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub(crate) fn seek(&mut self, pos: usize) {
        self.pos = pos;
    }

    pub(crate) fn read_exact(&mut self, len: usize) -> Result<&'a [u8], SffError> {
        let slice = slice_at(self.data, self.pos as i64, len)?;
        self.pos = self.pos.saturating_add(len);
        Ok(slice)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, SffError> {
        Ok(self.read_exact(1)?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, SffError> {
        let b = self.read_exact(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, SffError> {
        let b = self.read_exact(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

/// Reads a slice at a possibly negative file offset, like `Seek` + `ReadFull`.
pub(crate) fn slice_at(data: &[u8], offset: i64, len: usize) -> Result<&[u8], SffError> {
    if offset < 0 {
        return Err(SffError::UnexpectedEof);
    }
    let start = usize::try_from(offset).map_err(|_| SffError::UnexpectedEof)?;
    let end = start.checked_add(len).ok_or(SffError::UnexpectedEof)?;
    if end > data.len() {
        return Err(SffError::UnexpectedEof);
    }
    Ok(&data[start..end])
}
