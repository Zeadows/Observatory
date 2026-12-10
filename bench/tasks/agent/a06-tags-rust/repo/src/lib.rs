pub mod parse;
pub mod render;

pub fn summarize(input: &str) -> String {
    let tags = input
        .split(',')
        .filter_map(parse::normalize)
        .collect::<Vec<_>>();
    render::render(&tags)
}
