use super::intent::ResearchDepth;

pub fn build_queries(topic: &str, depth: ResearchDepth) -> Vec<String> {
    let count = depth.query_count();
    let mut queries = Vec::with_capacity(count);

    queries.push(format!("{topic} explained"));

    if count >= 2 {
        queries.push(format!("what is {topic} definition"));
    }
    if count >= 3 {
        queries.push(format!("{topic} how it works"));
    }
    if count >= 4 {
        queries.push(format!("{topic} examples and applications"));
    }
    if count >= 5 {
        queries.push(format!("{topic} history and background"));
    }
    if count >= 6 {
        queries.push(format!("{topic} benefits and limitations"));
    }
    if count >= 7 {
        queries.push(format!("{topic} future trends"));
    }
    if count >= 8 {
        queries.push(format!("{topic} comparison with alternatives"));
    }

    queries
}
