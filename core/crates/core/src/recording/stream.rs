//! Format of version 8: a stream of chunks, sent to the live analysis while they are written to the file. A stream cut
//! at any place is still valid up to its last complete chunk.
//!
//! A chunk is a JSON object on one line. The samples follow the line of their chunk as four columns of little-endian
//! 64-bit numbers: all the times, then the accelerations on X, on Y and on Z.

use std::io::{self, BufRead, Read};

use serde::{Deserialize, Serialize};

use super::{Context, Details, Measurement, Sample, Subject, invalid_file};
use crate::Error;

const FORMAT: u32 = 2;
const COLUMNS: usize = 4;
const NUMBER_SIZE: usize = size_of::<f64>();

/// Line that starts a chunk
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "chunk", rename_all = "snake_case")]
enum Header {
    Start {
        format: u32,
        #[serde(default)]
        context: Box<Context>,
    },
    Measurement {
        name: String,
        subject: Subject,
        nominal_rate: f64,
    },
    Samples {
        count: usize,
    },
    Details(Details),
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Chunk {
    Start(Box<Context>),
    Measurement {
        name: String,
        subject: Subject,
        /// Samples per second announced by the accelerometer. The real rate is a bit different
        nominal_rate: f64,
    },
    /// Next samples of the current measurement
    Samples(Vec<Sample>),
    /// Details of the current measurement, sent once it is finished
    Details(Details),
    End,
}

/// Gives the chunks one by one, so that a test can be followed while it is recorded
pub struct ChunkReader<R> {
    content: R,
}

impl<R: BufRead> ChunkReader<R> {
    pub fn new(content: R) -> Self {
        Self { content }
    }

    /// Nothing is returned at the end of the stream, or when the last chunk is not complete
    fn read_chunk(&mut self) -> Result<Option<Chunk>, Error> {
        let mut line = Vec::new();
        self.content.read_until(b'\n', &mut line).map_err(invalid_file)?;
        if !line.ends_with(b"\n") {
            return Ok(None);
        }
        Ok(Some(match serde_json::from_slice(&line).map_err(invalid_file)? {
            Header::Start { format: FORMAT, context } => Chunk::Start(context),
            Header::Start { format, .. } => return Err(Error::InvalidFile(format!("unknown format {format}"))),
            Header::Measurement { name, subject, nominal_rate } => Chunk::Measurement { name, subject, nominal_rate },
            Header::Samples { count } => match self.read_samples(count).map_err(invalid_file)? {
                Some(samples) => Chunk::Samples(samples),
                None => return Ok(None),
            },
            Header::Details(details) => Chunk::Details(details),
            Header::End => Chunk::End,
        }))
    }

    fn read_samples(&mut self, count: usize) -> io::Result<Option<Vec<Sample>>> {
        let size = count.saturating_mul(COLUMNS * NUMBER_SIZE);
        let mut bytes = Vec::new();
        self.content.by_ref().take(size as u64).read_to_end(&mut bytes)?;
        if bytes.len() < size {
            return Ok(None);
        }
        let number = |index: usize| {
            let mut number = [0; NUMBER_SIZE];
            number.copy_from_slice(&bytes[index * NUMBER_SIZE..(index + 1) * NUMBER_SIZE]);
            f64::from_le_bytes(number)
        };
        Ok(Some((0..count).map(|row| [0, 1, 2, 3].map(|column| number(column * count + row))).collect()))
    }
}

impl<R: BufRead> Iterator for ChunkReader<R> {
    type Item = Result<Chunk, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.read_chunk().transpose()
    }
}

/// Puts the chunks of each measurement together
pub(super) struct Reader<'a> {
    chunks: ChunkReader<Box<dyn BufRead + 'a>>,
    /// Measurement whose start has been read
    current: Option<(Measurement, Details)>,
    is_complete: bool,
}

impl<'a> Reader<'a> {
    pub(super) fn open(content: Box<dyn BufRead + 'a>) -> Result<(Self, Context), Error> {
        let mut chunks = ChunkReader::new(content);
        let Some(Chunk::Start(context)) = chunks.next().transpose()? else {
            return Err(Error::InvalidFile("this is not a recording".to_string()));
        };
        Ok((Self { chunks, current: None, is_complete: false }, *context))
    }

    pub(super) fn next_measurement(&mut self) -> Result<Option<(Measurement, Details)>, Error> {
        while let Some(chunk) = self.chunks.next().transpose()? {
            match (chunk, &mut self.current) {
                (Chunk::Measurement { name, subject, .. }, current) => {
                    let measurement = Measurement { name, subject, samples: Vec::new(), steady_periods: None };
                    if let Some(finished) = current.replace((measurement, Details::default())) {
                        return Ok(Some(finished));
                    }
                }
                (Chunk::Samples(samples), Some((measurement, _))) => measurement.samples.extend(samples),
                (Chunk::Details(new_details), Some((measurement, details))) => {
                    *details = new_details;
                    measurement.steady_periods = details.steady_periods.take();
                }
                (Chunk::End, current) => {
                    self.is_complete = true;
                    return Ok(current.take());
                }
                _ => return Err(Error::InvalidFile("unexpected chunk".to_string())),
            }
        }
        Ok(self.current.take())
    }

    pub(super) fn is_truncated(&self) -> bool {
        !self.is_complete
    }
}
