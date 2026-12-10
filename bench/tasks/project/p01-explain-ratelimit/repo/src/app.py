from ratelimit import Limiter, handle

LIMITER = Limiter(rate=5, capacity=10)
