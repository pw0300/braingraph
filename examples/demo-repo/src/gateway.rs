use crate::limiter::TokenBucket;

pub fn handle_edge_request(bucket: &mut TokenBucket) -> bool {
    bucket.check_quota(1)
}
