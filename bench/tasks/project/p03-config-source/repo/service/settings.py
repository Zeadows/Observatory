import os

DEFAULT_DB = "sqlite:///local.db"


def database_url():
    return os.environ.get("ORBIT_DATABASE_URL", DEFAULT_DB)
