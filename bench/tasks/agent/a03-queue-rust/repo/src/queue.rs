#[derive(Default)]
pub struct Queue {
    jobs: Vec<String>,
}

impl Queue {
    pub fn enqueue(&mut self, job: String) {
        self.jobs.push(job);
    }

    pub fn next_job(&mut self) -> Option<String> {
        self.jobs.pop()
    }
}
