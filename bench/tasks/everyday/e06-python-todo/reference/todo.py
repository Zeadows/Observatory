import argparse
import tkinter as tk


class TodoList:
    def __init__(self):
        self.items = []

    def add(self, text):
        if text := text.strip():
            self.items.append(text)

    def remove(self, index):
        if 0 <= index < len(self.items):
            self.items.pop(index)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--headless", action="store_true")
    if parser.parse_args().headless:
        tk.Tcl()
        return

    todo = TodoList()
    root = tk.Tk()
    root.title("To-do")
    entry = tk.Entry(root, width=36)
    listing = tk.Listbox(root, width=36)

    def redraw():
        listing.delete(0, tk.END)
        for item in todo.items:
            listing.insert(tk.END, item)

    def add(_event=None):
        todo.add(entry.get())
        entry.delete(0, tk.END)
        redraw()

    def remove():
        selected = listing.curselection()
        if selected:
            todo.remove(selected[0])
            redraw()

    entry.pack(padx=12, pady=8)
    entry.bind("<Return>", add)
    tk.Button(root, text="Add", command=add).pack()
    listing.pack(padx=12, pady=8, fill="both", expand=True)
    tk.Button(root, text="Remove selected", command=remove).pack(pady=(0, 8))
    entry.focus_set()
    root.mainloop()


if __name__ == "__main__":
    main()
