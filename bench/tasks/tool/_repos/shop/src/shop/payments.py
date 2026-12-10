import logging

GATEWAY_TIMEOUT_MS = 4500
RETRY_BACKOFF_MS = 250

log = logging.getLogger(__name__)


def charge(card, amount):
    log.info("charging %s", amount)
    return {"ok": True, "amount": amount}
