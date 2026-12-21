#include "artwork.h"

static void size_panel(GtkWidget *outer, GtkAllocation *allocation, GtkAlignment *panel)
{
    (void)outer;
    guint left, right;
    guint margin = MAX(16, (allocation->width - 780) / 2);

    gtk_alignment_get_padding(panel, NULL, NULL, &left, &right);
    if (left != margin || right != margin)
        gtk_alignment_set_padding(panel, 8, 24, margin, margin);
}

static GtkWidget *first_child(GtkWidget *container)
{
    GList *children = gtk_container_get_children(GTK_CONTAINER(container));
    GtkWidget *first = children == NULL ? NULL : children->data;
    g_list_free(children);
    return first;
}

static gboolean paint_progress(GtkWidget *widget, GdkEventExpose *event, gpointer data)
{
    (void)data;
    GtkAllocation area;
    gtk_widget_get_allocation(widget, &area);
    cairo_t *cr = gdk_cairo_create(gtk_widget_get_window(widget));
    gdk_cairo_rectangle(cr, &event->area);
    cairo_clip(cr);
    if (!gtk_widget_get_has_window(widget))
        cairo_translate(cr, area.x, area.y);
    cairo_rectangle(cr, 0, 0, area.width, area.height);
    cairo_clip(cr);
    GtkStyle *style = gtk_widget_get_style(widget);
    gdk_cairo_set_source_color(cr, &style->bg[GTK_STATE_NORMAL]);
    cairo_paint(cr);

    double track_width = MAX(0, area.width - 4);
    double filled = track_width * gtk_progress_bar_get_fraction(GTK_PROGRESS_BAR(widget));
    if (gtk_widget_get_direction(widget) == GTK_TEXT_DIR_RTL) {
        cairo_translate(cr, area.width, 0);
        cairo_scale(cr, -1, 1);
    }
    cairo_save(cr);
    rounded_rectangle(cr, 2, 5, track_width, 8, 4);
    cairo_clip(cr);
    cairo_set_source_rgb(cr, 0.25, 0.23, 0.30);
    cairo_paint(cr);
    cairo_rectangle(cr, 2, 5, filled, 8);
    cairo_set_source_rgb(cr, 0.69, 0.62, 1);
    cairo_fill(cr);
    cairo_restore(cr);
    if (gtk_widget_get_direction(widget) == GTK_TEXT_DIR_RTL) {
        cairo_scale(cr, -1, 1);
        cairo_translate(cr, -area.width, 0);
    }

    const gchar *status = gtk_progress_bar_get_text(GTK_PROGRESS_BAR(widget));
    if (status != NULL) {
        PangoLayout *text = gtk_widget_create_pango_layout(widget, status);
        pango_layout_set_width(text, area.width * PANGO_SCALE);
        pango_layout_set_ellipsize(text, PANGO_ELLIPSIZE_MIDDLE);
        pango_layout_set_alignment(text, PANGO_ALIGN_CENTER);
        cairo_move_to(cr, 0, 20);
        cairo_set_source_rgb(cr, 0.92, 0.89, 0.97);
        pango_cairo_show_layout(cr, text);
        g_object_unref(text);
    }
    cairo_destroy(cr);
    return TRUE;
}

static void style_progress(GtkWidget *row)
{
    GtkWidget *target = gtk_widget_get_parent(row);
    if (target == NULL || g_strcmp0(gtk_widget_get_name(target), "senin-content") != 0 ||
        g_object_get_data(G_OBJECT(row), "senin-progress") != NULL)
        return;

    /* The cdebconf progress row has two padding boxes around its bar and status. */
    GtkWidget *padding = first_child(row);
    GtkWidget *stack = GTK_IS_VBOX(padding) ? first_child(padding) : NULL;
    GtkWidget *bar = GTK_IS_VBOX(stack) ? first_child(stack) : NULL;
    if (!GTK_IS_PROGRESS_BAR(bar))
        return;
    GtkWidget *window = gtk_widget_get_toplevel(row);
    GtkWidget *heading = g_object_get_data(G_OBJECT(window), "senin-heading");
    if (heading == NULL)
        return;

    GList *items = gtk_container_get_children(GTK_CONTAINER(stack));
    GtkWidget *detail = items->next == NULL ? NULL : items->next->data;
    g_list_free(items);
    if (GTK_IS_ENTRY(detail))
        gtk_entry_set_alignment(GTK_ENTRY(detail), 0.5);

    GtkWidget *title_container = gtk_widget_get_parent(heading);
    GtkWidget *title = gtk_label_new(NULL);
    gtk_label_set_use_markup(GTK_LABEL(title), TRUE);
    gtk_label_set_line_wrap(GTK_LABEL(title), TRUE);
    gtk_label_set_justify(GTK_LABEL(title), GTK_JUSTIFY_CENTER);
    gtk_widget_set_name(title, "senin-progress-title");
    g_object_bind_property(heading, "label", title, "label", G_BINDING_SYNC_CREATE);

    GtkWidget *art = gtk_alignment_new(0.5, 0.5, 0, 0);
    gtk_container_add(GTK_CONTAINER(art), senin_emblem(96));
    gtk_box_pack_start(GTK_BOX(stack), art, FALSE, FALSE, 10);
    gtk_box_pack_start(GTK_BOX(stack), title, FALSE, FALSE, 12);
    gtk_box_reorder_child(GTK_BOX(stack), art, 0);
    gtk_box_reorder_child(GTK_BOX(stack), title, 1);
    gtk_widget_show_all(art);
    gtk_widget_show(title);

    gtk_box_set_child_packing(GTK_BOX(target), row, TRUE, TRUE, 0, GTK_PACK_START);
    gtk_box_set_child_packing(GTK_BOX(row), padding, TRUE, TRUE, 52, GTK_PACK_START);
    gtk_box_set_child_packing(GTK_BOX(padding), stack, TRUE, FALSE, 0, GTK_PACK_START);
    gtk_widget_set_size_request(bar, -1, 42);
    g_signal_connect(bar, "expose-event", G_CALLBACK(paint_progress), NULL);
    g_signal_connect_object(row, "map", G_CALLBACK(gtk_widget_hide),
                            title_container, G_CONNECT_SWAPPED);
    g_signal_connect_object(row, "unmap", G_CALLBACK(gtk_widget_show),
                            title_container, G_CONNECT_SWAPPED);
    g_object_set_data(G_OBJECT(row), "senin-progress", GINT_TO_POINTER(TRUE));
}

static gboolean style_button(GSignalInvocationHint *hint, guint n_values,
                              const GValue *values, gpointer data)
{
    (void)hint;
    (void)n_values;
    (void)data;
    GtkWidget *button = g_value_get_object(values);

    if (GTK_IS_BUTTON(button)) {
        GtkWidget *window = gtk_widget_get_toplevel(button);
        if (GTK_IS_WINDOW(window) &&
            g_strcmp0(gtk_widget_get_name(window), "senin-debian-window") == 0 &&
            gtk_window_get_default_widget(GTK_WINDOW(window)) == button)
            gtk_widget_set_name(button, "senin-primary");
    }
    return TRUE;
}

static gboolean style_window(GSignalInvocationHint *hint, guint n_values,
                             const GValue *values, gpointer data)
{
    (void)hint;
    (void)n_values;
    (void)data;
    GtkWidget *window = g_value_get_object(values);

    if (GTK_IS_HBOX(window)) {
        style_progress(window);
        return TRUE;
    }
    if (!GTK_IS_WINDOW(window) || GTK_IS_DIALOG(window))
        return TRUE;

    gchar *theme = NULL;
    g_object_get(gtk_widget_get_settings(window), "gtk-theme-name", &theme, NULL);
    gboolean enabled = g_strcmp0(theme, "Clearlooks") == 0;
    g_free(theme);
    if (!enabled)
        return TRUE;

    /* cdebconf-gtk packs its banner and body into a two-child vertical box.
     * Leave other windows and any unrecognized frontend layout alone. */
    GtkWidget *outer = gtk_bin_get_child(GTK_BIN(window));
    if (!GTK_IS_VBOX(outer))
        return TRUE;

    GList *children = gtk_container_get_children(GTK_CONTAINER(outer));
    GtkWidget *body = NULL;
    if (g_list_length(children) == 2 && GTK_IS_EVENT_BOX(children->data) &&
        GTK_IS_HBOX(children->next->data))
        body = children->next->data;
    g_list_free(children);
    if (body == NULL)
        return TRUE;

    GtkWidget *column = first_child(body);
    if (!GTK_IS_VBOX(column))
        return TRUE;
    GList *sections = gtk_container_get_children(GTK_CONTAINER(column));
    GtkWidget *title = sections == NULL ? NULL : sections->data;
    GtkWidget *target = sections == NULL || sections->next == NULL ? NULL : sections->next->data;
    g_list_free(sections);
    GtkWidget *holder = GTK_IS_HBOX(title) ? first_child(title) : NULL;
    GtkWidget *heading = GTK_IS_VBOX(holder) ? first_child(holder) : NULL;
    if (GTK_IS_LABEL(heading) && GTK_IS_VBOX(target)) {
        gtk_widget_set_name(title, "senin-title");
        gtk_widget_set_name(target, "senin-content");
        g_object_set_data(G_OBJECT(window), "senin-heading", heading);
    }

    GtkWidget *canvas = gtk_event_box_new();
    GtkWidget *panel = gtk_alignment_new(0.5, 0.5, 1, 1);
    GtkWidget *surface = gtk_event_box_new();
    GtkWidget *inset = gtk_alignment_new(0.5, 0.5, 1, 1);
    gtk_widget_set_name(window, "senin-debian-window");
    gtk_widget_set_name(canvas, "senin-canvas");
    gtk_alignment_set_padding(GTK_ALIGNMENT(panel), 8, 24, 16, 16);
    gtk_alignment_set_padding(GTK_ALIGNMENT(inset), 12, 12, 12, 12);
    gtk_container_add(GTK_CONTAINER(panel), surface);
    gtk_container_add(GTK_CONTAINER(surface), inset);
    gtk_widget_reparent(body, inset);
    gtk_box_pack_start(GTK_BOX(outer), panel, TRUE, TRUE, 0);
    g_object_ref(outer);
    gtk_container_remove(GTK_CONTAINER(window), outer);
    gtk_container_add(GTK_CONTAINER(canvas), outer);
    g_object_unref(outer);
    gtk_container_add(GTK_CONTAINER(window), canvas);
    gtk_widget_show_all(canvas);

    g_signal_connect_object(outer, "size-allocate", G_CALLBACK(size_panel), panel, 0);
    return TRUE;
}

G_MODULE_EXPORT void gtk_module_init(gint *argc, gchar ***argv)
{
    (void)argc;
    (void)argv;
    gpointer widget_class = g_type_class_ref(GTK_TYPE_WIDGET);
    guint realize = g_signal_lookup("realize", GTK_TYPE_WIDGET);
    guint map = g_signal_lookup("map", GTK_TYPE_WIDGET);
    g_signal_add_emission_hook(realize, 0, style_window, NULL, NULL);
    g_signal_add_emission_hook(map, 0, style_button, NULL, NULL);
    g_type_class_unref(widget_class);
}
