pub mod compression;
pub mod crypto;
pub mod entropy;
pub mod error;
pub mod fastcdc;
pub mod pairing;
pub mod scheduler;
pub mod session;
pub mod storage;
pub mod superblock;
pub mod transport;

pub use error::{RailPipeError, Result};
pub use railpipe_proto as proto;
pub use session::{
    InputFileSpec, RailPipeReceiver, RailPipeSender, SessionConfig, SessionController,
    SessionOutcome,
};
pub use transport::{
    adb::{AdbDevice, AdbForward, AdbWatcher},
    discovery::{DiscoveredPeer, DiscoveryService},
    tcp::{TcpListenerHost, TcpTransport},
    PipeMetrics, Transport,
};
