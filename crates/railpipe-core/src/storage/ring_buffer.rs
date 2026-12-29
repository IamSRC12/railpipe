use std::sync::Arc;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};

/// An item buffered inside the decoupled producer/consumer ring buffer.
pub struct RingItem<T> {
    pub value: T,
    pub bytes: usize,
    _permit: OwnedSemaphorePermit,
}

/// Decoupled byte-budgeted ring buffer (16–32 MiB default) so storage latency never stalls pipes.
#[derive(Clone)]
pub struct BoundedRingProducer<T> {
    tx: mpsc::UnboundedSender<RingItem<T>>,
    budget: Arc<Semaphore>,
    capacity_bytes: usize,
}

pub struct BoundedRingConsumer<T> {
    rx: mpsc::UnboundedReceiver<RingItem<T>>,
}

pub fn bounded_ring_buffer<T>(
    capacity_bytes: usize,
) -> (BoundedRingProducer<T>, BoundedRingConsumer<T>) {
    let cap = capacity_bytes.max(1024 * 1024);
    let (tx, rx) = mpsc::unbounded_channel();
    let budget = Arc::new(Semaphore::new(cap));
    (
        BoundedRingProducer {
            tx,
            budget,
            capacity_bytes: cap,
        },
        BoundedRingConsumer { rx },
    )
}

impl<T> BoundedRingProducer<T> {
    pub fn capacity_bytes(&self) -> usize {
        self.capacity_bytes
    }

    pub fn available_bytes(&self) -> usize {
        self.budget.available_permits()
    }

    /// Push an item into the ring buffer, applying backpressure only if the 16–32 MiB budget is full.
    pub async fn push(&self, value: T, byte_len: usize) -> Result<(), T> {
        let permits = byte_len.min(self.capacity_bytes).max(1) as u32;
        let permit = match self.budget.clone().acquire_many_owned(permits).await {
            Ok(p) => p,
            Err(_) => return Err(value),
        };
        let item = RingItem {
            value,
            bytes: byte_len,
            _permit: permit,
        };
        self.tx.send(item).map_err(|e| e.0.value)
    }
}

impl<T> BoundedRingConsumer<T> {
    /// Pop the next item, releasing its byte budget immediately after the caller finishes writing.
    pub async fn pop(&mut self) -> Option<RingItem<T>> {
        self.rx.recv().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ring_buffer_enforces_byte_budget_and_releases() {
        let (prod, mut cons) = bounded_ring_buffer::<u32>(2 * 1024 * 1024);
        prod.push(1, 1024 * 1024).await.unwrap();
        assert_eq!(prod.available_bytes(), 1024 * 1024);
        let item = cons.pop().await.unwrap();
        assert_eq!(item.value, 1);
        drop(item);
        assert_eq!(prod.available_bytes(), 2 * 1024 * 1024);
    }

    #[tokio::test]
    async fn ring_buffer_clamps_minimum_capacity_and_streams_in_order() {
        let (prod, mut cons) = bounded_ring_buffer::<u32>(64);
        assert_eq!(prod.capacity_bytes(), 1024 * 1024);

        let chunk = 256 * 1024;
        for i in 0..3u32 {
            prod.push(i, chunk).await.unwrap();
        }
        assert_eq!(prod.available_bytes(), 256 * 1024);

        for expected in 0..3u32 {
            let item = cons.pop().await.unwrap();
            assert_eq!(item.value, expected);
            assert_eq!(item.bytes, chunk);
            drop(item);
        }
        assert_eq!(prod.available_bytes(), prod.capacity_bytes());
    }
}
