pub fn evaluate(input: &str) -> Result<f64, String> {
    let mut parser = Parser { rest: input };
    let value = parser.expression()?;
    if parser.rest.trim().is_empty() && value.is_finite() {
        Ok(value)
    } else {
        Err("Unexpected input or result".into())
    }
}

struct Parser<'a> {
    rest: &'a str,
}

impl Parser<'_> {
    fn take(&mut self, token: char) -> bool {
        self.rest = self.rest.trim_start();
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn expression(&mut self) -> Result<f64, String> {
        let mut value = self.term()?;
        loop {
            if self.take('+') {
                value += self.term()?;
            } else if self.take('-') {
                value -= self.term()?;
            } else {
                return Ok(value);
            }
        }
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut value = self.factor()?;
        loop {
            if self.take('*') {
                value *= self.factor()?;
            } else if self.take('/') {
                let divisor = self.factor()?;
                if divisor == 0.0 {
                    return Err("Cannot divide by zero".into());
                }
                value /= divisor;
            } else {
                return Ok(value);
            }
        }
    }

    fn factor(&mut self) -> Result<f64, String> {
        if self.take('-') {
            return Ok(-self.factor()?);
        }
        if self.take('+') {
            return self.factor();
        }
        if self.take('(') {
            let value = self.expression()?;
            return self.take(')').then_some(value).ok_or("Expected ')'".into());
        }
        let end = self
            .rest
            .bytes()
            .take_while(|b| b.is_ascii_digit() || *b == b'.')
            .count();
        let (number, remaining) = self.rest.split_at(end);
        self.rest = remaining;
        number.parse().map_err(|_| "Expected a number".into())
    }
}
