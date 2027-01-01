# Line 3: an asynchronous comprehension
async def collect(source):
    return [x async for x in source]
