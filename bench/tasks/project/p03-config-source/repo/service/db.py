from service.settings import database_url


def connect():
    return database_url()
