#include "artwork.h"

typedef struct {
    gint width;
    gint height;
    gint artwork_width;
    GdkPixbuf *wallpaper;
    GdkPixbuf *symbol;
} WelcomeLayout;

static void paint_cover(cairo_t *cr, GdkPixbuf *image, double x, double y,
                        double width, double height)
{
    if (image == NULL)
        return;

    gint image_width = gdk_pixbuf_get_width(image);
    gint image_height = gdk_pixbuf_get_height(image);
    double scale = MAX(width / image_width, height / image_height);
    cairo_save(cr);
    cairo_translate(cr, x + (width - image_width * scale) / 2,
                    y + (height - image_height * scale) / 2);
    cairo_scale(cr, scale, scale);
    gdk_cairo_set_source_pixbuf(cr, image, 0, 0);
    cairo_paint(cr);
    cairo_restore(cr);
}

static void paint_artwork(cairo_t *cr, const WelcomeLayout *layout, double x, double y)
{
    gint width = layout->artwork_width;
    gint height = layout->height;
    cairo_save(cr);
    cairo_rectangle(cr, x, y, width, height);
    cairo_clip(cr);
    cairo_set_source_rgb(cr, 0.09, 0.16, 0.36);
    cairo_paint(cr);
    paint_cover(cr, layout->wallpaper, x, y, width, height);
    cairo_set_source_rgba(cr, 0.025, 0.04, 0.13, 0.20);
    cairo_paint(cr);

    if (layout->symbol != NULL) {
        double mark_width = gdk_pixbuf_get_width(layout->symbol);
        double mark_height = gdk_pixbuf_get_height(layout->symbol);
        gdk_cairo_set_source_pixbuf(cr, layout->symbol, x + (width - mark_width) / 2,
                                  y + (height - mark_height) / 2);
        cairo_paint(cr);
    }
    cairo_restore(cr);
}

static gboolean paint_background(GtkWidget *window, GdkEventExpose *event, WelcomeLayout *layout)
{
    (void)event;
    GtkAllocation area;
    gtk_widget_get_allocation(window, &area);
    cairo_t *cr = gdk_cairo_create(gtk_widget_get_window(window));
    double x = (area.width - layout->width) / 2.0;
    double y = (area.height - layout->height) / 2.0;

    cairo_set_source_rgb(cr, 0.052, 0.063, 0.089);
    cairo_paint(cr);
    cairo_save(cr);
    rounded_rectangle(cr, x, y, layout->width, layout->height, 22);
    cairo_clip(cr);
    cairo_set_source_rgb(cr, 0.105, 0.121, 0.164);
    cairo_paint(cr);
    paint_artwork(cr, layout, x + layout->width - layout->artwork_width, y);
    cairo_restore(cr);

    rounded_rectangle(cr, x + 0.5, y + 0.5, layout->width - 1, layout->height - 1, 21.5);
    cairo_set_source_rgba(cr, 0.78, 0.85, 0.98, 0.19);
    cairo_set_line_width(cr, 1);
    cairo_stroke(cr);
    cairo_destroy(cr);
    return FALSE;
}

static gboolean paint_button(GtkWidget *widget, GdkEventExpose *event, gpointer data)
{
    (void)data;
    GtkAllocation area;
    gtk_widget_get_allocation(widget, &area);
    cairo_t *cr = gdk_cairo_create(gtk_widget_get_window(widget));
    gdk_cairo_rectangle(cr, &event->area);
    cairo_clip(cr);
    if (!gtk_widget_get_has_window(widget))
        cairo_translate(cr, area.x, area.y);

    GtkStateType state = gtk_widget_get_state(widget);
    if (state == GTK_STATE_PRELIGHT)
        cairo_set_source_rgb(cr, 0.74, 0.86, 1);
    else if (state == GTK_STATE_ACTIVE)
        cairo_set_source_rgb(cr, 0.47, 0.66, 0.91);
    else
        cairo_set_source_rgb(cr, 0.62, 0.78, 1);
    rounded_rectangle(cr, 4, 4, area.width - 8, area.height - 8, 10);
    cairo_fill(cr);

    if (gtk_widget_has_focus(widget)) {
        cairo_set_source_rgb(cr, 0.67, 0.80, 0.99);
        cairo_set_line_width(cr, 1.5);
        rounded_rectangle(cr, 1, 1, area.width - 2, area.height - 2, 13);
        cairo_stroke(cr);
    }

    PangoLayout *label = gtk_widget_create_pango_layout(
        widget, gtk_button_get_label(GTK_BUTTON(widget)));
    PangoFontDescription *font = pango_font_description_from_string("DejaVu Sans Bold 10");
    pango_layout_set_font_description(label, font);
    pango_font_description_free(font);
    gint label_width, label_height;
    pango_layout_get_pixel_size(label, &label_width, &label_height);
    cairo_move_to(cr, (area.width - label_width) / 2.0, (area.height - label_height) / 2.0);
    cairo_set_source_rgb(cr, 0.07, 0.12, 0.21);
    pango_cairo_show_layout(cr, label);
    g_object_unref(label);
    cairo_destroy(cr);
    return TRUE;
}

int main(int argc, char **argv)
{
    if (!gtk_init_check(&argc, &argv))
        return 0;

    GtkWidget *window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    GdkScreen *screen = gtk_window_get_screen(GTK_WINDOW(window));
    gint screen_width = gdk_screen_get_width(screen);
    gint screen_height = gdk_screen_get_height(screen);
    WelcomeLayout layout = {
        .width = MIN(944, screen_width - 40),
        .height = MIN(496, screen_height - 40),
    };
    layout.artwork_width = layout.width * 52 / 100;
    layout.wallpaper = gdk_pixbuf_new_from_file("/usr/share/graphics/senin-wallpaper.png", NULL);
    gint mark_size = MIN(164, layout.artwork_width * 4 / 10);
    layout.symbol = gdk_pixbuf_new_from_file_at_scale(
        "/usr/share/graphics/senin-symbol.png", mark_size, mark_size, TRUE, NULL);

    gtk_window_set_title(GTK_WINDOW(window), "Install Senin OS");
    gtk_window_set_decorated(GTK_WINDOW(window), FALSE);
    gtk_window_set_default_size(GTK_WINDOW(window), screen_width, screen_height);
    gtk_widget_set_app_paintable(window, TRUE);
    g_signal_connect(window, "expose-event", G_CALLBACK(paint_background), &layout);
    g_signal_connect(window, "destroy", G_CALLBACK(gtk_main_quit), NULL);

    gint text_width = layout.width - layout.artwork_width;
    gint padding = MIN(48, text_width / 10);
    GtkWidget *center = gtk_alignment_new(0.5, 0.5, 0, 0);
    GtkWidget *frame = gtk_hbox_new(FALSE, 0);
    GtkWidget *body = gtk_alignment_new(0, 0.5, 1, 0);
    GtkWidget *art = gtk_alignment_new(0, 0, 0, 0);
    GtkWidget *stack = gtk_vbox_new(FALSE, 12);
    GtkWidget *title = gtk_label_new("Install Senin OS");
    GtkWidget *description = gtk_label_new("Choose your language, set up an account, and select a disk.");
    GtkWidget *action = gtk_alignment_new(0, 0.5, 0, 0);
    GtkWidget *next = gtk_button_new_with_label("Continue");

    gtk_widget_set_name(title, "senin-welcome-title");
    gtk_widget_set_name(description, "senin-welcome-description");
    gtk_misc_set_alignment(GTK_MISC(title), 0, 0.5);
    gtk_misc_set_alignment(GTK_MISC(description), 0, 0.5);
    gtk_label_set_line_wrap(GTK_LABEL(title), TRUE);
    gtk_label_set_line_wrap(GTK_LABEL(description), TRUE);
    gtk_widget_set_size_request(title, text_width - padding * 2, -1);
    gtk_widget_set_size_request(description, text_width - padding * 2, -1);
    gtk_widget_set_size_request(next, 132, 48);
    gtk_widget_set_can_default(next, TRUE);
    g_signal_connect(next, "clicked", G_CALLBACK(gtk_main_quit), NULL);
    g_signal_connect(next, "expose-event", G_CALLBACK(paint_button), NULL);
    gtk_container_add(GTK_CONTAINER(action), next);
    gtk_box_pack_start(GTK_BOX(stack), title, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(stack), description, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(stack), action, FALSE, FALSE, 10);
    gtk_alignment_set_padding(GTK_ALIGNMENT(body), 0, 0, padding, padding);
    gtk_widget_set_size_request(body, text_width, layout.height);
    gtk_widget_set_size_request(art, layout.artwork_width, layout.height);
    gtk_container_add(GTK_CONTAINER(body), stack);
    gtk_box_pack_start(GTK_BOX(frame), body, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(frame), art, FALSE, FALSE, 0);
    gtk_container_add(GTK_CONTAINER(center), frame);
    gtk_container_add(GTK_CONTAINER(window), center);
    gtk_widget_grab_default(next);
    gtk_widget_grab_focus(next);
    gtk_widget_show_all(window);

    /* The installer starts X without a window manager to set the pointer. */
    GdkCursor *cursor = gdk_cursor_new_for_display(gtk_widget_get_display(window), GDK_LEFT_PTR);
    gdk_window_set_cursor(gtk_widget_get_window(window), cursor);
    gdk_cursor_unref(cursor);

    gtk_main();
    g_clear_object(&layout.wallpaper);
    g_clear_object(&layout.symbol);
    return 0;
}
