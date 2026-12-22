//! Starts listening for events before a test makes the change it waits for.
use std::future::Future;
use std::task::Poll;

use tokio::task::JoinHandle;

/// Runs `next` far enough to subscribe, then leaves it waiting in the background. A plain
/// `spawn` only promises to start at some point, so the change could come first and be missed.
pub async fn listen<Fut>(next: Fut) -> JoinHandle<Fut::Output>
where
    Fut: Future + Send + 'static,
    Fut::Output: Send + 'static,
{
    let mut next = Box::pin(next);
    match std::future::poll_fn(|context| Poll::Ready(next.as_mut().poll(context))).await {
        Poll::Ready(output) => tokio::spawn(std::future::ready(output)),
        Poll::Pending => tokio::spawn(next),
    }
}
