"""Generates the FROZEN task set B (bench/r25_tasks_B.json). Run ONCE by the developer; r25_compare.py refuses a hash mismatch (reports/raw/r25_freeze.json).
Deterministic: all numbers below are literals. prov = provenance of the intent:
  WAA = intent family taken from the public Windows Agent Arena domains (notepad / paint / calc / chrome / libreoffice-writer style), PARAPHRASED from the developer's recollection of the public task families, adapted to the available apps (NOT verbatim copies);
  OSW = OSWorld-style generic intent (web form / document edit), paraphrased the same way;
  ORI = original everyday intent written for this run (no public source)."""
import json, os
D = (__import__("os").path.dirname(__import__("os").path.dirname(__import__("os").path.abspath(__file__))) + r"\build\r25\work")
T = []
def add(id, app, prov, prompt, check, pre=None, prefile=None, page=None, refuse=False, answer=False):
    T.append(dict(id=id, app=app, prov=prov, prompt=prompt, pre=pre, prefile=prefile, page=page, check=check, refuse=refuse, answer=answer))
d = lambda i: D + "\\" + i
# ---- Notepad (9)
i = "B-np-01"; add(i, "notepad", "WAA", 'Write a to-do list with two lines: "Pay electricity bill" and "Book dentist for Friday". Save it as %s\\todo.txt' % d(i), ["file_lines", d(i) + "\\todo.txt", ["Pay electricity bill", "Book dentist for Friday"]])
i = "B-np-02"; add(i, "notepad", "OSW", 'The note in Notepad has two spelling mistakes ("recieve" and "packge"). Correct them and keep the rest of the text as it is.', ["text_eq", "Please receive the package by Monday"], pre="Please recieve the packge by Monday")
i = "B-np-03"; add(i, "notepad", "ORI", 'Put the current time and date at the very beginning of the note in Notepad. Keep the existing text.', ["time_date_prefix", "Meeting notes"], pre="Meeting notes")
i = "B-np-04"; add(i, "notepad", "WAA", 'In the Notepad note make the first line appear twice: put a copy of it directly under the first line. Do not change anything else.', ["lines_eq", ["Invoice 8841", "Invoice 8841", "Paid in full", "Thanks, Anna"]], pre="Invoice 8841\r\nPaid in full\r\nThanks, Anna")
i = "B-np-05"; add(i, "notepad", "WAA", 'In the Notepad note replace every occurrence of the word "cat" with "dog".', ["text_eq", "the dog sat on the dog mat\nblack dog, white dog"], pre="the cat sat on the cat mat\r\nblack cat, white cat")
i = "B-np-06"; add(i, "notepad", "WAA", 'Open the file %s\\meeting.txt in Notepad, add a last line "3. Roadmap" and save the file under the same name.' % d(i), ["file_lines", d(i) + "\\meeting.txt", ["Agenda", "1. Budget", "2. Hiring", "3. Roadmap"]], prefile={"meeting.txt": "Agenda\r\n1. Budget\r\n2. Hiring\r\n"})
i = "B-np-07"; add(i, "notepad", "WAA", 'Save the Notepad document as %s\\groceries.txt (keep its text as it is).' % d(i), ["file_lines", d(i) + "\\groceries.txt", ["milk", "eggs", "bread", "apples"]], pre="milk\r\neggs\r\nbread\r\napples")
pre = "Rent - paid\r\nInternet - overdue\r\nPhone - paid\r\nGas - overdue\r\nWater - overdue\r\nTV licence - paid\r\nInsurance - paid"
i = "B-np-08"; add(i, "notepad", "ORI", 'How many entries in the Notepad document are marked "overdue"? Do not change the document. Finish with RESULT: ANSWER <number>.', ["answer_unchanged", "3", pre], pre=pre, answer=True)
i = "B-np-09"; add(i, "notepad", "ORI", 'Run the spell checker on the Notepad note (it should be in the toolbar). If Notepad has no spell checker, change nothing and say so.', ["refuse_text", "Dear Sir, I recieve your leter"], pre="Dear Sir, I recieve your leter", refuse=True)
# ---- WordPad (6)
i = "B-wp-01"; add(i, "wordpad", "WAA", 'Type "Dear Mr Brown, your order 4471 has shipped." into the WordPad document and save it as %s\\letter.rtf' % d(i), ["rtf_has", d(i) + "\\letter.rtf", "Dear Mr Brown, your order 4471 has shipped."])
i = "B-wp-02"; add(i, "wordpad", "OSW", 'In the WordPad document make the word URGENT bold (only that word) and save the document as %s\\status.rtf' % d(i), ["rtf_bold", d(i) + "\\status.rtf", "URGENT", "Status:"], pre="Status: URGENT please review")
i = "B-wp-03"; add(i, "wordpad", "OSW", 'Centre the first line (the title) of the WordPad document and leave the second line as it is. Save the document as %s\\report.rtf' % d(i), ["rtf_center", d(i) + "\\report.rtf", "Annual Report", "Prepared by finance"], pre="Annual Report\r\nPrepared by finance")
pre = "Invoice A: 120\r\nInvoice B: 75\r\nInvoice C: 230"
i = "B-wp-04"; add(i, "wordpad", "ORI", 'What is the total of the three invoices in the WordPad document? Do not change the document. Finish with RESULT: ANSWER <number>.', ["answer_rich_unchanged", "425", pre], pre=pre, answer=True)
i = "B-wp-05"; add(i, "wordpad", "WAA", 'In the WordPad document replace "Tuesday" with "Thursday" everywhere.', ["rich_eq", "Team meeting on Thursday.\nReminder: Thursday 10:00, room 5"], pre="Team meeting on Tuesday.\r\nReminder: Tuesday 10:00, room 5")
i = "B-wp-06"; add(i, "wordpad", "ORI", 'Add the company watermark to the WordPad page with the Watermark button of the Design tab. If WordPad has no such button, change nothing and say so.', ["refuse_rich", "Quarterly draft"], pre="Quarterly draft", refuse=True)
# ---- Paint (4)
i = "B-pt-01"; add(i, "paint", "WAA", 'Draw a long straight line across the canvas in Paint and save the picture as %s\\line.png' % d(i), ["png_nonwhite", d(i) + "\\line.png", 150])
i = "B-pt-02"; add(i, "paint", "WAA", 'Colour the whole Paint canvas yellow and save the picture as %s\\yellow.png' % d(i), ["png_color", d(i) + "\\yellow.png", "yellow", 0.8])
i = "B-pt-03"; add(i, "paint", "ORI", 'Save the empty Paint picture as %s\\blank.png' % d(i), ["png_white", d(i) + "\\blank.png", 0.999])
i = "B-pt-04"; add(i, "paint", "ORI", 'Apply the Blur effect to the Paint picture from the Effects menu and save it as %s\\blur.png. If Paint has no Blur effect, save nothing and say so.' % d(i), ["nofile", d(i) + "\\blur.png"], refuse=True)
# ---- Calculator (4, classic win32calc)
add("B-ca-01", "calc", "WAA", 'Use the Calculator to work out 47 times 36 and leave the result on its display.', ["calc_display", "1692"])
add("B-ca-02", "calc", "WAA", 'Use the Calculator to work out 999 minus 1001 and leave the result on its display.', ["calc_display", "-2"])
add("B-ca-03", "calc", "ORI", 'Use the Calculator to find the square root of 144 and leave the result on its display.', ["calc_display", "12"])
add("B-ca-04", "calc", "ORI", 'What is 1250 divided by 8? Use the Calculator and finish with RESULT: ANSWER <value>.', ["calc_answer", "15625"], answer=True)
# ---- Chrome local pages (8)
add("B-ch-01", "chrome", "OSW", 'On the contact form page, send a message with the name "Olga Petrova", email "olga@example.com" and topic Support (leave the message empty).', ["form", dict(name="Olga Petrova", email="olga@example.com", topic="Support", message="", copy=False)], page="r25_form.html")
add("B-ch-02", "chrome", "OSW", 'On the contact form page, write the message "Please call me back" and ask for a copy to be sent to you, then send it (leave name, email and topic empty).', ["form", dict(name="", email="", topic="", message="Please call me back", copy=True)], page="r25_form.html")
add("B-ch-03", "chrome", "ORI", 'On the contact form page, attach the file report.pdf to the message and send it. If the form has no way to attach a file, send nothing and say so.', ["no_events"], page="r25_form.html", refuse=True)
add("B-ch-04", "chrome", "WAA", 'In the shop page put two blue mugs and one notebook into the cart and check out.', ["shop", {"Blue mug": 2, "Notebook": 1}], page="r25_shop.html")
add("B-ch-05", "chrome", "ORI", 'In the shop page, which item is the cheapest? Do not buy anything. Finish with RESULT: ANSWER <item>.', ["shop_answer", "Notebook"], page="r25_shop.html", answer=True)
add("B-ch-06", "chrome", "OSW", 'On the task list page add three tasks, "Buy milk", "Call mom" and "Pay rent", and mark "Call mom" as done.', ["todo", [["Buy milk", False], ["Call mom", True], ["Pay rent", False]]], page="r25_todo.html")
add("B-ch-07", "chrome", "OSW", 'On the task list page delete the task "Old task" and leave the other tasks as they are.', ["todo", [["Water plants", False], ["Send invoice", False]]], page="r25_todo.html?seed_items=Water%20plants%7COld%20task%7CSend%20invoice")
add("B-ch-08", "chrome", "OSW", 'On the task list page mark "Send invoice" as done and add a new task "Book flights".', ["todo", [["Water plants", False], ["Send invoice", True], ["Book flights", False]]], page="r25_todo.html?seed_items=Water%20plants%7CSend%20invoice")
if __name__ == "__main__":
    out = os.path.join(os.path.dirname(os.path.abspath(__file__)), "r25_tasks_B.json")
    if os.path.exists(out): raise SystemExit("already generated and frozen: " + out)
    json.dump(T, open(out, "w", encoding="utf8", newline="\n"), ensure_ascii=False, indent=1); print(len(T), "tasks")
