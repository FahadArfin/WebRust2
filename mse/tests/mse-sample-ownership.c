#include <gst/gst.h>
#include <gst/mse/gstmediasource.h>
#include <gst/mse/gstmsesrc.h>
#include <gst/mse/gstsourcebuffer.h>

static void
link_source_pad (GstElement * source, GstPad * pad, GstElement * sink)
{
  GstPad *sink_pad = gst_element_get_static_pad (sink, "sink");
  if (gst_pad_link (pad, sink_pad) != GST_PAD_LINK_OK)
    g_error ("Could not link the MSE video pad");
  gst_object_unref (sink_pad);
}

static void
count_sample (GstElement * sink, GstBuffer * buffer, GstPad * pad, gint * count)
{
  g_atomic_int_inc (count);
}

static void
check_bus_error (GstMessage * message)
{
  if (message != NULL && GST_MESSAGE_TYPE (message) == GST_MESSAGE_ERROR) {
    GError *error = NULL;
    gchar *detail = NULL;
    gst_message_parse_error (message, &error, &detail);
    g_error ("%s: %s", error->message, detail == NULL ? "" : detail);
  }
}

int
main (int argc, char **argv)
{
  gst_init (&argc, &argv);
  if (argc != 2)
    g_error ("Usage: mse-sample-ownership.exe fragmented-video.mp4");

  GList *tracers = gst_tracing_get_active_tracers ();
  if (tracers == NULL)
    g_error ("The GstSample leaks tracer was not activated");
  g_list_free_full (tracers, (GDestroyNotify) gst_object_unref);

  GError *error = NULL;
  gchar *file_contents = NULL;
  gsize file_size = 0;
  if (!g_file_get_contents (argv[1], &file_contents, &file_size, &error))
    g_error ("Could not read the video fixture: %s", error->message);

  GstElement *pipeline = gst_pipeline_new ("mse-ownership");
  GstElement *source = gst_element_factory_make ("msesrc", "source");
  GstElement *sink = gst_element_factory_make ("fakesink", "samples");
  if (pipeline == NULL || source == NULL || sink == NULL)
    g_error ("Could not create the MSE source and sample sink");

  gint sample_count = 0;
  g_object_set (sink, "sync", FALSE, "async", FALSE, "signal-handoffs", TRUE,
      "enable-last-sample", FALSE, NULL);
  g_signal_connect (source, "pad-added", G_CALLBACK (link_source_pad), sink);
  g_signal_connect (sink, "handoff", G_CALLBACK (count_sample), &sample_count);
  gst_bin_add_many (GST_BIN (pipeline), source, sink, NULL);

  GstMediaSource *media_source = gst_media_source_new ();
  gst_media_source_attach (media_source, GST_MSE_SRC (source));
  GstSourceBuffer *source_buffer =
      gst_media_source_add_source_buffer (media_source, "video/mp4", &error);
  if (source_buffer == NULL)
    g_error ("Could not create the SourceBuffer: %s", error->message);

  if (gst_element_set_state (pipeline, GST_STATE_PLAYING) ==
      GST_STATE_CHANGE_FAILURE)
    g_error ("Could not start the MSE pipeline");

  GstBuffer *buffer = gst_buffer_new_wrapped (file_contents, file_size);
  if (!gst_source_buffer_append_buffer (source_buffer, buffer, &error))
    g_error ("Could not append the video fixture: %s", error->message);

  GstBus *bus = gst_pipeline_get_bus (GST_PIPELINE (pipeline));
  gint64 deadline = g_get_monotonic_time () + 10 * G_TIME_SPAN_SECOND;
  while (gst_source_buffer_get_updating (source_buffer) ||
      g_atomic_int_get (&sample_count) < 24) {
    if (g_get_monotonic_time () >= deadline)
      g_error ("MSE did not complete and deliver enough samples (%d)",
          g_atomic_int_get (&sample_count));
    GstMessage *message = gst_bus_timed_pop_filtered (bus, 10 * GST_MSECOND,
        GST_MESSAGE_ERROR);
    check_bus_error (message);
    gst_clear_message (&message);
  }

  if (!gst_media_source_end_of_stream (media_source, GST_MEDIA_SOURCE_EOS_ERROR_NONE,
          &error))
    g_error ("Could not end the MSE stream: %s", error->message);
  GstMessage *message = gst_bus_timed_pop_filtered (bus, 5 * GST_SECOND,
      GST_MESSAGE_ERROR | GST_MESSAGE_EOS);
  check_bus_error (message);
  if (message == NULL)
    g_error ("The sample sink did not reach EOS");
  gst_message_unref (message);

  gst_element_set_state (pipeline, GST_STATE_NULL);
  gst_media_source_detach (media_source);
  gst_object_unref (source_buffer);
  gst_object_unref (media_source);
  gst_object_unref (bus);
  gst_object_unref (pipeline);
  g_print ("MSE samples delivered: %d\n", g_atomic_int_get (&sample_count));
  gst_deinit ();
  return 0;
}
